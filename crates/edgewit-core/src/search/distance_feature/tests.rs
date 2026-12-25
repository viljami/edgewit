//! What `distance_feature` finds, with the scores of OpenSearch 3.10.1. Its errors are in the compat tests
//! (`distance_feature.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::search::tests::recorded::Texts;

#[fixture]
fn texts() -> Texts {
    let properties = json!({
        "d": {"type": "date"}, "nanos": {"type": "date_nanos"}, "g": {"type": "geo_point"},
        "unindexed": {"type": "date", "index": false}, "no_values": {"type": "date", "doc_values": false},
        "place": {"type": "geo_point", "index": false}, "al": {"type": "alias", "path": "d"}, "n": {"type": "long"},
    });
    let texts = Texts::new(&json!({"mappings": {"properties": properties}}), &[], &[]);
    let documents = [
        (json!("2024-01-01"), json!("10,10")),
        (
            json!("2024-01-02T12:00:00Z"),
            json!({"lat": 10, "lon": 10.5}),
        ),
        (json!("2024-01-10"), json!("11,11")),
        (json!(null), json!(null)),
        (
            json!(["2023-12-01", "2024-01-03"]),
            json!(["0,0", "10,10.1"]),
        ),
    ];
    for (id, (date, place)) in documents.into_iter().enumerate() {
        let source = json!({
            "d": date, "nanos": date, "unindexed": date, "no_values": date, "g": place, "place": place, "n": id,
        });
        texts.write(&id.to_string(), &source);
    }
    texts
}

/// The query on `field` with the origin and pivot of most tests, and the parameters of `more` in their place.
fn near(field: &str, more: &Value) -> Value {
    let mut all = match field {
        "g" | "place" => json!({"origin": "10,10", "pivot": "10km"}),
        _ => json!({"origin": "2024-01-01", "pivot": "1d"}),
    };
    all["field"] = json!(field);
    for (name, value) in more.as_object().unwrap() {
        all[name] = value.clone();
    }
    json!({ "distance_feature": all })
}

const DAYS: &str = "0:0.50000 1:0.66667 2:0.11111 4:0.50000";

#[rstest]
#[case::date("d", json!({}), DAYS)]
#[case::date_nanos("nanos", json!({}), DAYS)]
#[case::alias("al", json!({}), DAYS)]
#[case::unindexed_date("unindexed", json!({}), "")]
#[case::unindexed_place("place", json!({"pivot": "1e9km"}), "0:1.00000 1:1.00000 2:1.00000 4:1.00000")]
#[case::unmapped("none", json!({}), "")]
#[case::number_of_millis("d", json!({"origin": 1_704_067_200_000_i64}), "0:1.00000 1:0.40000 2:0.10000 4:0.33333")]
#[case::rounded_up("d", json!({"origin": "2024"}), DAYS)]
#[case::half_a_day("d", json!({"pivot": "12h"}), "0:0.33333 1:0.50000 2:0.05882 4:0.33333")]
#[case::longer_than_the_nanoseconds_hold("d", json!({"pivot": "1000000d"}), "0:1.00000 1:1.00000 2:0.99999 4:1.00000")]
#[case::boosted("d", json!({"boost": 2.5}), "0:1.25000 1:1.66667 2:0.27778 4:1.25000")]
#[case::boosted_by_a_text("d", json!({"boost": "2", "_name": "x"}), "0:1.00000 1:1.33333 2:0.22222 4:1.00000")]
#[case::places("g", json!({}), "0:1.00000 1:0.15443 2:0.06026 4:0.47731")]
#[case::places_as_an_array("g", json!({"origin": [10, 10]}), "0:1.00000 1:0.15443 2:0.06026 4:0.47731")]
#[case::places_with_the_suffix_of_a_double("g", json!({"pivot": "1d"}), "0:1.00000 1:0.00002 2:0.00001 4:0.00009")]
#[case::no_doc_values("no_values", json!({}), "! unexpected docvalues type NONE for field 'no_values' (expected one of [SORTED_NUMERIC, NUMERIC]). Re-index with correct docvalues type.")]
#[case::months("d", json!({"pivot": "1M"}), "! failed to create query: failed to parse setting [distance_feature.pivot] with value [1M] as a time value: unit is missing or unrecognized")]
#[case::minus_one("nanos", json!({"pivot": "-1"}), "! failed to create query: pivotDistance must be > 0, got -1000000")]
#[case::minus_one_day("d", json!({"pivot": "-1d"}), "! failed to create query: pivotDistance must be > 0, got -86400000")]
#[case::no_length("g", json!({"pivot": "0km"}), "! failed to create query: pivotDistance must be > 0, got 0.0")]
#[case::north_of_the_pole("g", json!({"origin": "90.1,10"}), "! failed to create query: invalid latitude 90.1; must be between -90.0 and 90.0")]
#[case::another_type("n", json!({}), "! failed to create query: Illegal data type of [long]![distance_feature] query can only be run on a date, date_nanos or geo_point field type!")]
fn finds_what_opensearch_finds(
    texts: Texts,
    #[case] field: &str,
    #[case] more: Value,
    #[case] found: &str,
) {
    assert_eq!(texts.found(&near(field, &more)), found);
}

#[rstest]
#[case::boosted_and_filtered(json!({"must": near("d", &json!({})), "filter": {"range": {"n": {"gte": 2}}}, "boost": 2}), "2:0.22222 4:1.00000")]
#[case::given_twice(json!({"should": [near("d", &json!({})), near("d", &json!({}))]}), "0:1.00000 1:1.33333 2:0.22222 4:1.00000")]
fn counts_beside_other_queries(texts: Texts, #[case] bool: Value, #[case] found: &str) {
    assert_eq!(texts.found(&json!({ "bool": bool })), found);
}

#[rstest]
#[case::date("d", json!({}), "LongDistanceFeatureQuery(field=,origin=1704153599999,pivotDistance=86400000)")]
#[case::nanos("nanos", json!({"boost": 2}), "(LongDistanceFeatureQuery(field=,origin=1704153599999999999,pivotDistance=86400000000000))^2.0")]
#[case::place("g", json!({}), "LatLonPointDistanceFeatureQuery(field=,originLat=10.0,originLon=10.0,pivotDistance=10000.0)")]
#[case::unmapped("none", json!({}), "MatchNoDocsQuery(\"Can't run [distance_feature] query on unmapped fields!\")")]
fn is_shown_as_lucene_shows_it(
    texts: Texts,
    #[case] field: &str,
    #[case] more: Value,
    #[case] shown: &str,
) {
    assert_eq!(texts.shown(&near(field, &more)), shown);
}

/// Each step of the score. A date is rounded, as the numbers of an explanation have 24 bits here.
#[rstest]
#[case::date("d", "value - origin", &[("weight", 2.0), ("pivotDistance", 86_400_000.0), ("origin", 1_704_153_600_000.0), ("current value", 1_704_240_000_000.0)])]
#[case::place("g", "distance", &[("weight", 2.0), ("pivotDistance", 10_000.0), ("originLat", 10.0), ("originLon", 10.0), ("current lat", 10.0), ("current lon", 10.1), ("distance", 10_950.572)])]
fn is_explained_by_the_nearest_value(
    texts: Texts,
    #[case] field: &str,
    #[case] of: &str,
    #[case] steps: &[(&str, f64)],
) {
    let (matched, why) = texts.explained(&near(field, &json!({"boost": 2})), "4");
    assert!(matched);
    let expected = format!(
        "Distance score, computed as weight * pivotDistance / (pivotDistance + abs({of})) from:"
    );
    assert_eq!(why["description"], expected);
    let shown = why["details"].as_array().unwrap();
    assert_eq!(shown.len(), steps.len());
    for (step, (name, value)) in shown.iter().zip(steps) {
        assert_eq!(step["description"], *name);
        let off = step["value"].as_f64().unwrap() / value - 1.0;
        assert!(off.abs() < 1e-6, "{step}");
    }
}

#[rstest]
fn a_document_without_a_value_does_not_match(texts: Texts) {
    assert!(!texts.explained(&near("d", &json!({})), "3").0);
}
