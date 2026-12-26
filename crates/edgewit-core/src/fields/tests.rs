use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "b": {"type": "byte"},
        "p": {"type": "double"},
        "r": {"type": "float"},
        "h": {"type": "half_float"},
        "u": {"type": "unsigned_long"},
        "s": {"type": "scaled_float", "scaling_factor": 10},
        "f": {"type": "boolean"},
        "at": {"type": "date"},
        "es": {"type": "date", "format": "epoch_second"},
        "meta": {"properties": {"tag": {"type": "keyword"}}}
    }}))
    .unwrap()
}

#[test]
fn documents_yield_their_mapped_values_by_path() {
    let source = r#"{"k":["x",5],"n":"7.9","p":2,"r":0.1,"f":"","at":"2026-01-02","es":1,
        "meta":[{"tag":"a"},{"tag":null}],"meta.tag":"b","nope":1}"#;
    let mut values = extract(&mappings(), "1", source);
    values.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        values,
        [
            ("at".to_owned(), Indexed::Date(1_767_312_000_000)),
            ("es".to_owned(), Indexed::Date(1000)),
            ("f".to_owned(), Indexed::Bool(false)),
            ("k".to_owned(), Indexed::Keyword("x".to_owned())),
            ("k".to_owned(), Indexed::Keyword("5".to_owned())),
            ("meta.tag".to_owned(), Indexed::Keyword("a".to_owned())),
            ("meta.tag".to_owned(), Indexed::Keyword("b".to_owned())),
            ("n".to_owned(), Indexed::Long(7)),
            ("p".to_owned(), Indexed::Double(2.0)),
            ("r".to_owned(), Indexed::Double(f64::from(0.1_f32))),
        ]
    );
}

/// Only `keyword` values, after `ignore_above` has measured them as they were sent.
#[test]
fn keywords_are_normalized() {
    let keyword = json!({"type": "keyword", "normalizer": "lowercase", "ignore_above": 3});
    let mappings = Mappings::parse(&json!({"properties": {
        "k": keyword, "t": {"type": "text", "fields": {"raw": keyword}}, "n": {"type": "long"},
    }}))
    .unwrap();

    let mut values = extract(
        &mappings,
        "1",
        r#"{"k": ["AB", "ABCD", true], "t": "Ab", "n": 5}"#,
    );

    values.sort_by(|a, b| a.0.cmp(&b.0));
    values.retain(|(path, _)| path != "t");
    let keyword = |path: &str, text: &str| (path.to_owned(), Indexed::Keyword(text.to_owned()));
    assert_eq!(
        values,
        [
            keyword("k", "ab"),
            ("n".to_owned(), Indexed::Long(5)),
            keyword("t.raw", "ab"),
        ]
    );
}

#[rstest]
#[case("b", json!(300), None)]
#[case("b", json!("-12"), Some(Indexed::Long(-12)))]
#[case("n", json!(9_223_372_036_854_775_807_i64), Some(Indexed::Long(i64::MAX)))]
#[case("n", json!("abc"), None)]
#[case("f", json!("yes"), None)]
#[case("k", json!(1.5), Some(Indexed::Keyword("1.5".to_owned())))]
#[case("at", json!("never"), None)]
#[case("h", json!(79.99), Some(Indexed::Half(79.99)))]
#[case("h", json!("65519"), Some(Indexed::Half(65519.0)))]
#[case("h", json!(65520), None)]
#[case("u", json!("18446744073709551615.9"), Some(Indexed::Unsigned(u64::MAX)))]
#[case("u", json!(-1), None)]
#[case("s", json!("79.96"), Some(Indexed::Double(80.0)))]
#[case("s", json!("NaN"), None)]
fn query_values_coerce_like_documents(
    #[case] path: &str,
    #[case] value: Value,
    #[case] expected: Option<Indexed>,
) {
    let mappings = mappings();
    assert_eq!(coerce(lookup(&mappings, path).unwrap(), &value), expected);
}

#[test]
fn lookup_walks_objects() {
    let mappings = mappings();
    assert!(matches!(
        lookup(&mappings, "meta"),
        Some(FieldType::Object(_))
    ));
    assert_eq!(lookup(&mappings, "meta.tag"), Some(&FieldType::Keyword));
    assert_eq!(lookup(&mappings, "meta.nope"), None);
    assert_eq!(lookup(&mappings, "k.x"), None);
}

#[test]
fn leaves_list_every_field_with_multi_fields() {
    let mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "o": {"properties": {"n": {"type": "long"}}},
        "k": {"type": "keyword"}
    }}))
    .unwrap();
    assert_eq!(leaves(&mappings), ["k", "o.n", "t", "t.raw"]);
}

#[test]
fn what_nothing_reads_is_not_indexed() {
    let mut mappings = Mappings::parse(&json!({"properties": {
        "gone": {"type": "keyword", "index": false, "doc_values": false},
        "column": {"type": "keyword", "index": false},
        "term": {"type": "keyword", "doc_values": false},
        "words": {"type": "text", "index": false},
        "day": {"type": "date", "index": false, "doc_values": false},
        "o": {"type": "nested", "properties": {
            "gone": {"type": "keyword", "index": false, "doc_values": false}, "n": {"type": "long"}
        }}
    }}))
    .unwrap();
    mappings.follows_options = true;
    let source = json!({"gone": "a", "column": "b", "term": "c", "words": "d", "day": 0, "o": {"gone": "e", "n": 1}});
    let paths = |values: Vec<(String, Indexed)>| -> Vec<String> {
        let fields = values.into_iter();
        let fields = fields.filter(|(_, value)| !matches!(value, Indexed::Object(_)));
        fields.map(|(path, _)| path).collect()
    };
    let mut found = paths(indexed(&mappings, "1", &source.to_string()));
    found.sort();
    assert_eq!(found, ["column", "day", "o.n", "term"]);
    assert_eq!(paths(of_object(&mappings, "o", &source["o"], &[])), ["o.n"]);
}

/// The fields of every kind, skipping values that do not fit when `skips`.
fn lenient(skips: bool) -> Mappings {
    let mut mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"},
        "t": {"type": "text", "fields": {"n": {"type": "long"}}},
        "n": {"type": "long"},
        "p": {"type": "double"},
        "f": {"type": "boolean"},
        "at": {"type": "date"},
        "ip": {"type": "ip"},
        "g": {"type": "geo_point"},
        "o": {"type": "nested", "properties": {"n": {"type": "long"}}}
    }}))
    .unwrap();
    mappings.skips.malformed = skips;
    mappings
}

#[rstest]
#[case::number(json!({"n": "x"}), &["n"])]
#[case::one_of_several(json!({"n": [1, "x", "y"]}), &["n"])]
#[case::several_fields(json!({"p": "x", "at": "x", "ip": "x"}), &["at", "ip", "p"])]
#[case::sub_field(json!({"t": "x"}), &["t.n"])]
#[case::in_an_object(json!({"o": [{"n": 1}, {"n": "x"}]}), &["o.n"])]
#[case::point(json!({"g": "x!"}), &["g"])]
#[case::point_as_an_object(json!({"g": {"a": 1}}), &["g"])]
#[case::fits(json!({"n": 1, "p": "1.5", "at": 0, "ip": "::1", "g": [1, 2]}), &[])]
#[case::null(json!({"n": null, "g": null, "at": [null]}), &[])]
#[case::null_among_points(json!({"g": [null, {"lat": 1, "lon": 2}]}), &["g"])]
#[case::no_number(json!({"n": "", "p": ""}), &[])]
#[case::no_date(json!({"at": "", "ip": ""}), &["at", "ip"])]
#[case::objects(json!({"n": {"a": 1}, "at": {"a": 1}, "ip": {"a": 1}}), &[])]
#[case::silent(json!({"k": {"a": 1}, "f": "x"}), &[])]
fn a_document_names_the_fields_it_skipped(#[case] source: Value, #[case] names: &[&str]) {
    let source = source.to_string();
    let indexed: Vec<Indexed> = indexed(&lenient(true), "1", &source)
        .into_iter()
        .filter_map(|(path, value)| (path == IGNORED).then_some(value))
        .collect();
    let expected: Vec<Indexed> = names
        .iter()
        .map(|name| Indexed::Keyword((*name).to_owned()))
        .collect();

    assert_eq!(ignored(&lenient(true), &source), names);
    assert_eq!(indexed, expected);
    assert_eq!(ignored(&lenient(false), &source), Vec::<String>::new());
}

/// The other values of the field stay, but one bad point leaves out those before it.
#[test]
fn what_fits_beside_a_skipped_value_is_kept() {
    let source = json!({"n": [1, "x", 2], "g": [[1, 2], "x!"]}).to_string();
    let values = extract(&lenient(true), "1", &source);

    assert_eq!(
        values,
        [
            ("n".to_owned(), Indexed::Long(1)),
            ("n".to_owned(), Indexed::Long(2))
        ]
    );
}

#[test]
fn a_metadata_field_is_a_keyword_without_doc_values() {
    let mappings = mappings();
    for name in METADATA {
        assert_eq!(metadata(name), Some(name));
        assert_eq!(lookup(&mappings, name), Some(&FieldType::Keyword));
        assert_eq!(
            with_doc_values(&mappings, name).unwrap_err().reason,
            format!("Fielddata is not supported on field [{name}] of type [{name}]")
        );
    }
    assert_eq!(metadata("k"), None);
}

/// OpenSearch's `scaled_float` skips a value without a word.
#[test]
fn a_scaled_float_skips_in_silence() {
    let mut mappings = mappings();
    mappings.skips.malformed = true;

    let named = ignored(&mappings, r#"{"h": "x", "s": "x", "p": "x"}"#);

    assert_eq!(named, ["h", "p"]);
}

/// A text is named, as in OpenSearch; a JSON number is left out without a word.
#[rstest]
#[case::text(r#"{"u": "-1"}"#, &["u"])]
#[case::negative(r#"{"u": -1}"#, &[])]
#[case::too_large(r#"{"u": 1e30}"#, &[])]
fn unsigned_numbers_out_of_range(#[case] source: &str, #[case] names: &[&str]) {
    let mappings = Mappings::parse(&json!({"properties": {
        "u": {"type": "unsigned_long", "ignore_malformed": true},
    }}))
    .unwrap();
    assert_eq!(ignored(&mappings, source), names);
}

/// The altitude ends a point: what follows it makes the value malformed, and the point is kept.
#[rstest]
#[case::altitude(r#"{"g": [1, 2, 3]}"#, &[])]
#[case::more(r#"{"g": [1, 2, 3, 4]}"#, &["g"])]
fn a_point_with_more_than_an_altitude(#[case] source: &str, #[case] names: &[&str]) {
    let mappings = Mappings::parse(&json!({"properties": {
        "g": {"type": "geo_point", "ignore_malformed": true},
    }}))
    .unwrap();
    assert_eq!(ignored(&mappings, source), names);
    assert_eq!(extract(&mappings, "1", source).len(), 1);
}
