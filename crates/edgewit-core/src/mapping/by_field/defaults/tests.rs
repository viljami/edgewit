use rstest::rstest;
use serde_json::{Value, json};

use super::filled;
use crate::mapping::Skips;

/// `[definition, what OpenSearch 3.10.1 shows]`.
#[test]
fn every_type_as_recorded() {
    let recorded: Vec<[Value; 2]> =
        serde_json::from_str(include_str!("tests/recorded.json")).unwrap();
    assert_eq!(recorded.len(), 36);
    for [definition, shown] in recorded {
        let found = filled(&definition, Skips::default());
        assert_eq!(found, shown, "{definition}");
    }
}

/// What the definition sets goes over the default, and the analyzers of a search follow the one before them.
#[rstest]
#[case::set(json!({"type": "boolean", "null_value": true, "meta": {"a": "b"}}), "null_value", json!(true))]
#[case::meta(json!({"type": "boolean", "meta": {"a": "b"}}), "meta", json!({"a": "b"}))]
#[case::left_out(json!({"type": "keyword"}), "ignore_above", json!(2_147_483_647))]
#[case::searched_as_indexed(json!({"type": "text", "analyzer": "a"}), "search_quote_analyzer", json!("a"))]
#[case::phrases_as_searches(json!({"type": "text", "analyzer": "a", "search_analyzer": "b"}), "search_quote_analyzer", json!("b"))]
#[case::a_part(
    json!({"type": "text", "fielddata_frequency_filter": {"min": 0.5}}), "fielddata_frequency_filter",
    json!({"min": 0.5, "max": 2_147_483_647.0, "min_segment_size": 0})
)]
fn one_parameter(#[case] definition: Value, #[case] name: &str, #[case] expected: Value) {
    assert_eq!(filled(&definition, Skips::default())[name], expected);
}

#[test]
fn sub_fields_have_theirs() {
    let definition = json!({"type": "text", "fields": {"raw": {"type": "keyword"}}});
    let found = filled(&definition, Skips::default());
    assert_eq!(found["fields"]["raw"]["normalizer"], "default");
}

#[rstest]
#[case::no_type_of_opensearch(json!({"type": "knn_vector", "dimension": 2}))]
#[case::alias(json!({"type": "alias", "path": "a"}))]
fn types_without_a_list_stay(#[case] definition: Value) {
    assert_eq!(filled(&definition, Skips::default()), definition);
}

#[rstest]
#[case::number("long", json!([true, false]))]
#[case::range("ip_range", json!([true, false]))]
#[case::shape("geo_shape", json!([true, false]))]
#[case::date("date", json!([true, null]))]
#[case::boolean("boolean", json!([null, null]))]
fn settings_of_the_index(#[case] kind: &str, #[case] expected: Value) {
    let skips = Skips {
        malformed: true,
        strict: true,
        ..Skips::default()
    };
    let found = filled(&json!({ "type": kind }), skips);
    assert_eq!(
        json!([found["ignore_malformed"], found["coerce"]]),
        expected
    );
}

/// As OpenSearch 3.10.1 shows it: with the parameters of its text.
#[test]
fn a_semantic_field_has_those_of_its_text() {
    let definition = json!({
        "type": "semantic", "model_id": "m", "raw_field_type": "text",
        "dense_embedding_config": {"method": {"engine": "lucene"}},
    });
    let expected: Value = serde_json::from_str(include_str!("tests/semantic.json")).unwrap();
    assert_eq!(filled(&definition, Skips::default()), expected);
}
