//! `ip_range`, `geo_distance`, `adjacency_matrix`, the two grids and `rare_terms` over an index with a few visits.

use super::{Engine, IndexMeta, Indices, MEMORY, Mappings, fixture, json, rstest};
use crate::{catalog::Catalog, shard::Change};
use serde_json::Value;
use std::sync::Arc;

/// The index `visits` with `docs`.
pub(super) fn index_of(docs: impl IntoIterator<Item = Value>) -> Indices {
    let properties = json!({
        "ip": {"type": "ip"}, "at": {"type": "geo_point"}, "tag": {"type": "keyword"}, "n": {"type": "long"},
        "ok": {"type": "boolean"}, "when": {"type": "date"}, "x": {"type": "double"}, "hops": {"type": "nested", "properties": {"ip": {"type": "ip"}, "n": {"type": "long"}}},
    });
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), MEMORY);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("visits").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": properties})).unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("visits", "0").unwrap();
    for (id, doc) in docs.into_iter().enumerate() {
        let source = doc.to_string();
        let write = |_: Option<&_>| Ok(Change::Index(source));
        shard.write(&id.to_string(), write).unwrap();
    }
    engine.refresh("visits").unwrap();
    Indices { _dir: dir, engine }
}

/// Four visits: two in Helsinki, one in Turku, and one without a place and an address.
#[fixture]
fn visits() -> Indices {
    index_of([
        json!({"ip": "10.0.0.1", "at": "60.17,24.94", "tag": ["a", "b"], "n": 1, "ok": true, "when": "2026-01-01"}),
        json!({"ip": "10.0.0.9", "at": "60.171,24.941", "tag": "a", "n": 2, "ok": true, "when": "2026-01-01T20:00:00Z"}),
        json!({"ip": "2001:db8::1", "at": "60.45,22.27", "tag": "c", "n": 3, "ok": false, "when": "2026-01-02T03:00:00Z"}),
        json!({"tag": "a", "n": 3, "ok": true}),
    ])
}

/// In a segment with many places they are read all at once after the first few, which must not change a bucket. Each
/// visit has two places, one north of the equator by a number of degrees, the other as far south.
#[rstest]
#[case::rings("geo_distance", json!({"field": "at", "origin": "0,0", "unit": "km", "ranges": [{"to": 1000}, {"from": 1000}]}), &[("*-1000.0", 9), ("1000.0-*", 71)])]
#[case::cells("geohash_grid", json!({"field": "at", "precision": 1}), &[("s", 45), ("k", 45), ("u", 35), ("h", 34)])]
fn many_places_fall_where_a_few_do(
    #[case] kind: &str,
    #[case] body: Value,
    #[case] expected: &[(&str, u64)],
) {
    let place = |degrees: i32| json!({"at": [[1, degrees], [1, -degrees]]});
    let visits = index_of((0..80).map(place));

    let found = counts(&visits, kind, &body);

    let found: Vec<(&str, u64)> = found
        .iter()
        .map(|(key, count)| (key.as_str(), *count))
        .collect();
    assert_eq!(found, expected);
}

/// The buckets of the aggregation of type `kind`, each as its key and its count.
fn counts(visits: &Indices, kind: &str, body: &Value) -> Vec<(String, u64)> {
    let shown = visits
        .aggregate("visits", &json!({"x": {kind: body}}))
        .unwrap();
    let text = |key: &Value| key.as_str().map_or_else(|| key.to_string(), str::to_owned);
    match &shown["x"]["buckets"] {
        Value::Array(buckets) => buckets
            .iter()
            .map(|bucket| (text(&bucket["key"]), bucket["doc_count"].as_u64().unwrap()))
            .collect(),
        Value::Object(buckets) => buckets
            .iter()
            .map(|(key, bucket)| (key.clone(), bucket["doc_count"].as_u64().unwrap()))
            .collect(),
        other => panic!("{other}"),
    }
}

#[rstest]
#[case::bounds("ip_range", json!({"field": "ip", "ranges": [{"from": "10.0.0.9"}, {"to": "10.0.0.9"}]}), &[("*-10.0.0.9", 1), ("10.0.0.9-*", 2)])]
#[case::block("ip_range", json!({"field": "ip", "ranges": [{"mask": "10.0.0.0/29"}, {"mask": "10.0.0.0/28", "key": "all"}]}), &[("10.0.0.0/29", 1), ("all", 2)])]
#[case::missing_address("ip_range", json!({"field": "ip", "missing": "10.0.0.1", "keyed": true, "ranges": [{"key": "one", "to": "10.0.0.2"}]}), &[("one", 2)])]
#[case::rings("geo_distance", json!({"field": "at", "origin": "60.17,24.94", "unit": "km", "ranges": [{"from": 10}, {"to": 10}]}), &[("10.0-*", 1), ("*-10.0", 2)])]
#[case::rings_by_key("geo_distance", json!({"field": "at", "origin": "60.17,24.94", "unit": "km", "keyed": true, "ranges": [{"to": 10, "key": "near"}]}), &[("near", 2)])]
#[case::geohashes("geohash_grid", json!({"field": "at", "precision": 3}), &[("ud9", 2), ("u6x", 1)])]
#[case::tiles("geotile_grid", json!({"field": "at", "precision": 7}), &[("7/72/37", 2), ("7/71/36", 1)])]
#[case::the_fullest_tile("geotile_grid", json!({"field": "at", "size": 1}), &[("7/72/37", 2)])]
#[case::tiles_in_a_box("geotile_grid", json!({"field": "at", "bounds": {"top": 61, "left": 22, "bottom": 60, "right": 23}}), &[("7/71/36", 1)])]
#[case::seen_once("rare_terms", json!({"field": "tag"}), &[("b", 1), ("c", 1)])]
#[case::the_rarest_first("rare_terms", json!({"field": "n", "max_doc_count": 2}), &[("1", 1), ("2", 1), ("3", 2)])]
#[case::picked("rare_terms", json!({"field": "tag", "exclude": ["b"]}), &[("c", 1)])]
#[case::pairs(
    "adjacency_matrix",
    json!({"filters": {"n3": {"term": {"n": 3}}, "a": {"term": {"tag": "a"}}, "none": {"term": {"tag": "z"}}}}),
    &[("a", 3), ("a&n3", 1), ("n3", 2)]
)]
#[case::only_pairs(
    "adjacency_matrix",
    json!({"filters": {"n3": {"term": {"n": 3}}, "a": {"term": {"tag": "a"}}}, "separator": "+", "show_only_intersecting": true}),
    &[("a+n3", 1)]
)]
fn a_document_is_in_the_buckets_it_fits(
    visits: Indices,
    #[case] kind: &str,
    #[case] body: Value,
    #[case] expected: &[(&str, u64)],
) {
    let found = counts(&visits, kind, &body);

    let found: Vec<(&str, u64)> = found
        .iter()
        .map(|(key, count)| (key.as_str(), *count))
        .collect();
    assert_eq!(found, expected);
}

#[rstest]
fn a_rare_boolean_shows_as_a_number_and_a_word(visits: Indices) {
    let shown = visits.aggregate("visits", &json!({"x": {"rare_terms": {"field": "ok"}}}));

    let expected = json!([{"key": 0, "key_as_string": "false", "doc_count": 1}]);
    assert_eq!(shown.unwrap()["x"]["buckets"], expected);
}

#[rstest]
fn bounds_show_beside_the_key(visits: Indices) {
    let body = json!({
        "ip": {"ip_range": {"field": "ip", "ranges": [{"from": "10.0.0.2", "to": "10.0.0.9"}]}},
        "at": {"geo_distance": {"field": "at", "origin": "60.17,24.94", "ranges": [{"from": 5, "to": 9.5}]}},
    });

    let shown = visits.aggregate("visits", &body).unwrap();

    let addresses =
        json!([{"key": "10.0.0.2-10.0.0.9", "from": "10.0.0.2", "to": "10.0.0.9", "doc_count": 0}]);
    assert_eq!(shown["ip"]["buckets"], addresses);
    let ring = json!([{"key": "5.0-9.5", "from": 5.0, "to": 9.5, "doc_count": 0}]);
    assert_eq!(shown["at"]["buckets"], ring);
}

/// The hits inside a bucket are as many as it counts, those without a value in the bucket of `missing` included.
#[rstest]
#[case::keyword("terms", json!({"field": "tag", "missing": "a"}))]
#[case::address("terms", json!({"field": "ip", "missing": "10.0.0.1"}))]
#[case::boolean("terms", json!({"field": "ok"}))]
#[case::rare("rare_terms", json!({"field": "ip", "missing": "10.0.0.2", "max_doc_count": 9}))]
#[case::histogram("histogram", json!({"field": "n", "interval": 2, "missing": 3}))]
#[case::range("range", json!({"field": "n", "ranges": [{"to": 3}, {"from": 3}]}))]
#[case::addresses("ip_range", json!({"field": "ip", "missing": "10.0.0.5", "ranges": [{"to": "10.0.0.5"}, {"from": "10.0.0.5"}]}))]
#[case::rings("geo_distance", json!({"field": "at", "missing": "60.17,24.94", "origin": "60.17,24.94", "ranges": [{"to": 9}, {"from": 9}]}))]
#[case::rings_by_key(
    "geo_distance",
    json!({"field": "at", "keyed": true, "origin": "60.17,24.94", "ranges": [{"from": 9, "key": "x"}, {"to": 9, "key": "x"}, {"from": 9}]})
)]
#[case::geohash("geohash_grid", json!({"field": "at", "missing": "60.45,22.27"}))]
#[case::tile("geotile_grid", json!({"field": "at", "missing": "60.45,22.27"}))]
#[case::box_of_tiles("geotile_grid", json!({"field": "at", "precision": 3, "bounds": {"top": 61, "left": 22, "bottom": 60, "right": 23}}))]
#[case::times("auto_date_histogram", json!({"field": "when", "buckets": 4, "missing": "2026-01-05T01:00:00Z"}))]
#[case::times_in_a_zone("auto_date_histogram", json!({"field": "when", "buckets": 2, "time_zone": "Asia/Tokyo", "missing": "2027-01-05"}))]
#[case::pairs("adjacency_matrix", json!({"filters": {"n3": {"term": {"n": 3}}, "a": {"term": {"tag": "a"}}}}))]
fn a_bucket_has_the_hits_it_counts(visits: Indices, #[case] kind: &str, #[case] body: Value) {
    let aggs = json!({"x": {kind: body, "aggs": {"hits": {"top_hits": {}}}}});

    let shown = visits.aggregate("visits", &aggs).unwrap();

    let buckets: Vec<&Value> = match &shown["x"]["buckets"] {
        Value::Array(buckets) => buckets.iter().collect(),
        Value::Object(buckets) => buckets.values().collect(),
        other => panic!("{other}"),
    };
    assert!(!buckets.is_empty(), "{shown}");
    for bucket in buckets {
        let total = &bucket["hits"]["hits"]["total"]["value"];
        assert_eq!(*total, bucket["doc_count"], "{bucket}");
    }
}

/// Bounds before the first address of a segment, past its last, and between two of them.
#[test]
fn ranges_of_addresses_may_end_anywhere() {
    let visits = index_of((0..200).map(|n| json!({"ip": format!("10.0.0.{n}"), "n": n % 2})));
    let ranges = json!([
        {"to": "9.0.0.0"}, {"to": "10.0.0.0"}, {"to": "10.0.0.100"}, {"to": "11.0.0.0"},
        {"from": "10.0.0.100"}, {"from": "10.0.0.199"}, {"from": "10.0.0.200"}, {"from": "::ffff:10.0.0.198", "to": "10.0.0.199"},
    ]);

    let found = counts(
        &visits,
        "ip_range",
        &json!({"field": "ip", "ranges": ranges}),
    );

    let counts: Vec<u64> = found.iter().map(|(_, count)| *count).collect();
    assert_eq!(counts, [0, 0, 100, 200, 100, 1, 1, 0]);
}

#[test]
fn filters_share_documents_past_the_first_64() {
    let visits = index_of((0..200).map(|n| json!({"n": n, "ok": n % 2 == 0})));
    let filters = json!({"high": {"range": {"n": {"gte": 150}}}, "even": {"term": {"ok": true}}});
    let aggs = json!({"x": {
        "adjacency_matrix": {"filters": filters},
        "aggs": {"n": {"min": {"field": "n"}}},
    }});

    let shown = visits.aggregate("visits", &aggs).unwrap();

    let expected = json!([
        {"key": "even", "doc_count": 100, "n": {"value": 0.0}},
        {"key": "even&high", "doc_count": 25, "n": {"value": 150.0}},
        {"key": "high", "doc_count": 50, "n": {"value": 150.0}},
    ]);
    assert_eq!(shown["x"]["buckets"], expected);
    let alone = counts(&visits, "adjacency_matrix", &json!({"filters": filters}));
    let counts: Vec<u64> = alone.iter().map(|(_, count)| *count).collect();
    assert_eq!(counts, [100, 25, 50]);
}

/// A `reverse_nested` inside makes the objects of a document go to their buckets at once.
#[test]
fn addresses_of_objects_lead_back_to_their_documents() {
    let visits =
        index_of([json!({"hops": [{"ip": "10.0.0.1"}, {"ip": "10.0.0.2"}, {"ip": "11.0.0.1"}]})]);
    let aggs = json!({"hops": {"nested": {"path": "hops"}, "aggs": {"x": {
        "ip_range": {"field": "hops.ip", "ranges": [{"mask": "10.0.0.0/8"}]},
        "aggs": {"visits": {"reverse_nested": {}}},
    }}}});

    let shown = visits.aggregate("visits", &aggs).unwrap();

    let bucket = &shown["hops"]["x"]["buckets"][0];
    assert_eq!(
        (&bucket["doc_count"], &bucket["visits"]["doc_count"]),
        (&json!(2), &json!(1))
    );
}

/// The buckets of a `composite` with the tiles of `at`, each as its tile and its hits.
fn tiles(visits: &Indices, precision: u8, size: usize) -> Vec<(Value, u64)> {
    let source = json!({"field": "at", "precision": precision, "missing_bucket": true});
    let composite = json!({"size": size, "sources": [{"tile": {"geotile_grid": source}}]});
    let aggs = json!({"x": {"composite": composite, "aggs": {"hits": {"top_hits": {}}}}});
    let shown = visits.aggregate("visits", &aggs).unwrap();
    let buckets = shown["x"]["buckets"].as_array().unwrap();
    let hits = |bucket: &Value| {
        let total = bucket["hits"]["hits"]["total"]["value"].as_u64().unwrap();
        assert_eq!(bucket["doc_count"], total, "{bucket}");
        (bucket["key"]["tile"].clone(), total)
    };
    buckets.iter().map(hits).collect()
}

#[rstest]
fn the_tiles_of_a_composite_come_in_their_order(visits: Indices) {
    let expected = [
        (json!(null), 1),
        (json!("7/71/36"), 1),
        (json!("7/72/37"), 2),
    ];
    assert_eq!(tiles(&visits, 7, 10), expected);
}

/// OpenSearch counts it once for each place.
#[test]
fn a_document_with_two_places_in_a_tile_counts_once_there() {
    let visits = index_of([json!({"at": [[24.94, 60.17], [22.27, 60.45]]})]);
    assert_eq!(tiles(&visits, 0, 10), [(json!("0/0/0"), 1)]);
}

/// A `geotile_grid` of its own stops at 10,000.
#[test]
fn a_composite_has_every_tile() {
    let places: Vec<Value> = (0..10_050)
        .map(|n| json!([f64::from(n) / 100.0, 0]))
        .collect();
    let visits = index_of([json!({ "at": places })]);
    let body = json!({"x": {"composite": {"size": 20_000, "sources": [{"tile": {"geotile_grid": {"field": "at", "precision": 29}}}]}}});
    let shown = visits.aggregate("visits", &body).unwrap();
    assert_eq!(shown["x"]["buckets"].as_array().unwrap().len(), 10_050);
}
