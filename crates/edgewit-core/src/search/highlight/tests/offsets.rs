//! `offsets`: where the marked words stand in the values.

use rstest::rstest;
use serde_json::{Value, json};

use super::{hit, hit_in};
use crate::create_body::CreateBody;

/// Each place as `[value, start, end]`.
fn places(highlight: &str, query: &str, source: &Value) -> Value {
    let hit = hit(highlight, query, source);
    let Some(Value::Object(fields)) = hit.get("highlight_offsets") else {
        return Value::Null;
    };
    let short = |place: &Value| json!([place["value"], place["start_offset"], place["end_offset"]]);
    let fields = fields.iter().map(|(field, places)| {
        let places = places.as_array().unwrap().iter().map(short).collect();
        (field.clone(), places)
    });
    Value::Object(fields.collect())
}

const SLOW: &str = r#"{"match": {"m": "slow"}}"#;

#[test]
fn a_hit_gets_the_places_next_to_its_fragments() {
    let source = json!({"m": "Slow request, slow disk"});

    let hit = hit(r#"{"offsets": true, "fields": {"m": {}}}"#, SLOW, &source);

    assert_eq!(
        Value::Object(hit),
        json!({
            "highlight": {"m": ["<em>Slow</em> request, <em>slow</em> disk"]},
            "highlight_offsets": {"m": [
                {"value": 0, "start_offset": 0, "end_offset": 4},
                {"value": 0, "start_offset": 14, "end_offset": 18},
            ]},
        })
    );
}

#[rstest]
#[case::utf_16_as_in_analyze(json!("h\u{e4}st \u{1d11e} slow, slow"), json!([[0, 8, 12], [0, 14, 18]]))]
#[case::each_value(json!(["slow", "fast", "so slow"]), json!([[0, 0, 4], [2, 3, 7]]))]
#[case::null_is_a_value_too(json!([null, "slow"]), json!([[1, 0, 4]]))]
fn places_count_characters_in_a_value(#[case] value: Value, #[case] expected: Value) {
    let found = places(
        r#"{"offsets": true, "fields": {"m": {}}}"#,
        SLOW,
        &json!({"m": value}),
    );
    assert_eq!(found, json!({"m": expected}));
}

/// The fragments show one of the three.
#[test]
fn every_marked_word_has_its_place_whatever_the_fragments_show() {
    let found = places(
        r#"{"offsets": true, "fragment_size": 9, "number_of_fragments": 1, "fields": {"m": {}}}"#,
        SLOW,
        &json!({"m": "a slow b, a slow c, a slow d"}),
    );
    assert_eq!(found, json!({"m": [[0, 2, 6], [0, 12, 16], [0, 22, 26]]}));
}

#[rstest]
#[case::nobody_asks(r#"{"fields": {"*": {}}}"#, Value::Null)]
#[case::one_field(
    r#"{"require_field_match": false, "fields": {"m": {"offsets": true}, "level": {}}}"#,
    json!({"m": [[0, 0, 4]]})
)]
#[case::all_but_one_field(
    r#"{"require_field_match": false, "offsets": true, "fields": {"m": {"offsets": false}, "level": {}}}"#,
    json!({"level": [[0, 0, 4]]})
)]
fn a_field_may_choose(#[case] highlight: &str, #[case] expected: Value) {
    let source = json!({"m": "slow", "level": "slow"});
    assert_eq!(places(highlight, SLOW, &source), expected);
}

/// A phrase is two words with a place each, and a `keyword` value is one as a whole.
#[rstest]
#[case::phrase(r#"{"match_phrase": {"m": "slow disk"}}"#, json!({"m": [[0, 5, 9], [0, 10, 14]]}))]
#[case::keyword(r#"{"term": {"host": "web-01"}}"#, json!({"host": [[1, 0, 6]]}))]
#[case::nothing_marked(r#"{"match_all": {}}"#, Value::Null)]
fn places_are_those_of_the_marks(#[case] query: &str, #[case] expected: Value) {
    let source = json!({"m": "disk slow disk", "host": ["web-02", "web-01"]});
    let found = places(r#"{"offsets": true, "fields": {"*": {}}}"#, query, &source);
    assert_eq!(found, expected);
}

/// A normalizer writes `ß` as `ss`; the document has the value as it was sent.
#[test]
fn a_normalized_value_is_measured_as_it_was_sent() {
    let index = json!({
        "settings": {"analysis": {"normalizer": {"plain": {"filter": ["asciifolding"]}}}},
        "mappings": {"properties": {
            "street": {"type": "keyword", "normalizer": "plain", "ignore_above": 9},
        }},
    });
    let index = CreateBody::parse(index.to_string().as_bytes()).unwrap();
    let source = json!({"street": ["Hauptstraße 12", "Straße"]});

    let hit = hit_in(
        &index.mappings,
        r#"{"offsets": true, "fields": {"*": {}}}"#,
        r#"{"term": {"street": "Strasse"}}"#,
        &source,
    );

    assert_eq!(
        Value::Object(hit),
        json!({
            "highlight": {"street": ["<em>Strasse</em>"]},
            "highlight_offsets": {"street": [{"value": 1, "start_offset": 0, "end_offset": 6}]},
        })
    );
}
