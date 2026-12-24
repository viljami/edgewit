//! `ip_range`, `geo_distance`, `adjacency_matrix`, `geohash_grid`, `geotile_grid` and `rare_terms`.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/index/>

use std::fmt::Write;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::call,
    filter_aggs::aggregated,
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index of two shards with 80 visits. Not every one has each field, and some have two addresses or places.
pub async fn visits() -> String {
    let index = unique_name("visits");
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {
            "ip": {"type": "ip"}, "at": {"type": "geo_point"}, "tag": {"type": "keyword"}, "n": {"type": "long"},
            "x": {"type": "double"}, "when": {"type": "date"}, "ok": {"type": "boolean"}, "text": {"type": "text"},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let mut bulk = String::new();
    for i in 0..80_i32 {
        let mut doc = json!({
            "n": if i < 60 { i % 7 } else { i },
            "x": f64::from(i) / 4.0,
            "ok": i % 3 == 0,
            "when": format!("2026-0{}-1{}", 1 + i % 4, i % 10),
            "text": "some words",
            "tag": [format!("t{}", i % 5), format!("u{}", i % 37)],
        });
        if i % 8 > 0 {
            doc["ip"] = match i % 9 {
                0 => json!([format!("10.0.0.{i}"), format!("192.168.{}.1", i % 3)]),
                1 => json!(format!("2001:db8::{i}")),
                _ => json!(format!("10.0.{}.{}", i % 3, i * 3)),
            };
        }
        if i % 6 > 0 {
            let place = |i: i32| {
                // Most around Helsinki, one in nine anywhere.
                let (lat, lon) = (f64::from(i * 29 % 160 - 80), f64::from(i * 41 % 350 - 175));
                let (north, east) = (f64::from(i * 7 % 13) / 50.0, f64::from(i * 5 % 11) / 25.0);
                if i % 9 == 0 {
                    [lon, lat]
                } else {
                    [24.75 + east, 60.1 + north]
                }
            };
            doc["at"] = if i % 11 == 0 {
                json!([place(i), place(i + 1)])
            } else {
                json!(place(i))
            };
        }
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{i}\"}}}}\n{doc}").unwrap();
    }
    let path = format!("/{index}/_bulk?refresh=true");
    let (status, answer) = call("POST", &path, Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    index
}

/// The answer to each of `requests`, aggregations by the name of what they show.
pub async fn answers(requests: impl IntoIterator<Item = (&str, Value)>) -> Value {
    answers_of(visits().await, requests).await
}

/// The same of `index`, which goes afterwards.
pub async fn answers_of(index: String, requests: impl IntoIterator<Item = (&str, Value)>) -> Value {
    answers_to(&json!({"match_all": {}}), index, requests).await
}

/// The same over what `query` finds.
pub async fn answers_to(
    query: &Value,
    index: String,
    requests: impl IntoIterator<Item = (&str, Value)>,
) -> Value {
    let mut shown = Map::new();
    for (name, aggs) in requests {
        let mut answer = aggregated(&index, query, &aggs).await;
        without_index(&mut answer);
        shown.insert(name.to_owned(), answer);
    }
    delete_index_quietly(&index).await;
    Value::Object(shown)
}

/// Takes the name of the index, another for each test, out of the hits in `shown`.
fn without_index(shown: &mut Value) {
    match shown {
        Value::Object(fields) => {
            fields.remove("_index");
            fields.values_mut().for_each(without_index);
        }
        Value::Array(items) => items.iter_mut().for_each(without_index),
        _ => {}
    }
}

/// The aggregation `x` of type `kind`.
pub fn x(kind: &str, body: Value) -> Value {
    let mut asked = json!({"x": {}});
    asked["x"][kind] = body;
    asked
}

/// The same with `aggs` in its buckets.
pub fn with(kind: &str, body: Value, aggs: Value) -> Value {
    let mut asked = x(kind, body);
    asked["x"]["aggs"] = aggs;
    asked
}

#[tokio::test]
async fn ranges_of_addresses() {
    let ip = |body| x("ip_range", body);
    let ranges =
        json!([{"to": "10.0.1.0"}, {"from": "10.0.1.0"}, {"from": "10.0.0.9", "to": "10.0.2.9"}]);
    let shown = answers([
        ("in the order of their bounds", ip(json!({"field": "ip", "ranges": ranges}))),
        ("by key", ip(json!({"field": "ip", "ranges": ranges, "keyed": true}))),
        (
            "blocks",
            with(
                "ip_range",
                json!({"field": "ip", "ranges": [
                    {"mask": "10.0.0.0/24"}, {"mask": "10.0.1.77/24"}, {"mask": "::/0"}, {"mask": "0.0.0.0/0"},
                    {"mask": "2001:db8::/32", "key": "docs"}, {"mask": "255.255.255.255/32"},
                ]}),
                json!({"most": {"max": {"field": "n"}}}),
            ),
        ),
        ("everything", ip(json!({"field": "ip", "missing": "10.0.0.3", "ranges": [
            {"key": "k", "from": "10.0.0.4"}, {}, {"from": null, "to": null}, {"key": 1, "from": "::ffff:10.0.0.7"},
        ]}))),
        ("empty ranges", ip(json!({"field": "ip", "ranges": [
            {"from": "10.0.0.9", "to": "10.0.0.1"}, {"from": "10.0.0.6", "to": "10.0.0.6"},
        ]}))),
        ("one that is no list", ip(json!({"field": "ip", "ranges": {"to": "10.0.0.5"}}))),
        ("the same twice", ip(json!({"field": "ip", "keyed": true, "ranges": [{"to": "10.0.0.5"}, {"to": "10.0.0.5"}]}))),
        ("no such field", ip(json!({"field": "nope", "ranges": ranges}))),
        ("no such field but a value", ip(json!({"field": "nope", "ranges": ranges, "missing": "10.0.1.6"}))),
        (
            "with the first visit",
            with(
                "ip_range",
                json!({"field": "ip", "ranges": [{"mask": "10.0.1.0/24"}, {"from": "2001:db8::"}]}),
                json!({"first": {"top_hits": {"size": 1, "sort": ["n"], "_source": ["ip", "n"]}}}),
            ),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn rings_around_a_place() {
    let near = |body| x("geo_distance", body);
    let rings = json!([{"to": 10}, {"from": 10, "to": 500}, {"from": 500}]);
    let shown = answers([
        ("kilometres", near(json!({"field": "at", "origin": "60.17,24.94", "unit": "km", "ranges": rings}))),
        (
            "by key",
            with(
                "geo_distance",
                json!({"field": "at", "origin": "60.17,24.94", "unit": "km", "ranges": rings, "keyed": true}),
                json!({"most": {"max": {"field": "n"}}}),
            ),
        ),
        ("on a plane", near(json!({
            "field": "at", "origin": [24.94, 60.17], "distance_type": "plane", "ranges": [{"to": 9000}, {"from": 9000}],
        }))),
        ("miles, in the order asked", near(json!({"field": "at", "origin": {"lat": 60.17, "lon": 24.94}, "unit": "mi", "ranges": [
            {"key": "near", "to": 5.5}, {"from": 0, "to": 1000}, {"from": null, "to": 5}, {},
        ]}))),
        ("around a geohash", near(json!({"field": "at", "center": "ud9wr", "unit": "miles", "ranges": rings}))),
        ("bounds as texts", near(json!({"field": "at", "point": "60.17,24.94", "unit": "km", "ranges": [{"from": "1", "to": "10"}]}))),
        ("a missing place", near(json!({"field": "at", "origin": "60.17,24.94", "ranges": rings, "missing": "60.17,24.94"}))),
        ("no such field", near(json!({"field": "nope", "origin": "60.17,24.94", "ranges": rings}))),
        (
            "with the first visit",
            with(
                "geo_distance",
                json!({"field": "at", "origin": "60.17,24.94", "unit": "km", "ranges": rings}),
                json!({"first": {"top_hits": {"size": 1, "sort": ["n", "x"], "_source": ["at", "n"]}}}),
            ),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn what_filters_share() {
    let matrix = |body| x("adjacency_matrix", body);
    let filters = json!({
        "third": {"term": {"ok": true}}, "first": {"term": {"tag": "t1"}}, "low": {"range": {"n": {"lt": 3}}},
        "none": {"term": {"tag": "none"}},
    });
    let shown = answers([
        ("pairs", matrix(json!({"filters": filters}))),
        (
            "another separator",
            with(
                "adjacency_matrix",
                json!({"filters": filters, "separator": " + "}),
                json!({"most": {"max": {"field": "x"}}}),
            ),
        ),
        ("only what two share", matrix(json!({"filters": filters, "show_only_intersecting": true}))),
        ("names that look like pairs", matrix(json!({"filters": {
            "b": {"term": {"tag": "t1"}}, "a&b": {"term": {"tag": "t2"}}, "a": {"term": {"ok": true}},
        }}))),
        (
            "with the first visit",
            with(
                "adjacency_matrix",
                json!({"filters": filters}),
                json!({"first": {"top_hits": {"size": 1, "sort": ["x"], "_source": ["x"]}}}),
            ),
        ),
        (
            "in buckets",
            json!({"t": {"terms": {"field": "ok"}, "aggs": matrix(json!({"filters": filters}))}}),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

/// `kind`, `geohash_grid` or `geotile_grid`, with what both take.
async fn cells(kind: &str, fine: u8) -> Value {
    let grid = |body| x(kind, body);
    let helsinki = json!({"top_left": "61,24", "bottom_right": "60,25"});
    answers([
        ("the default precision", grid(json!({"field": "at"}))),
        (
            "coarse",
            with(
                kind,
                json!({"field": "at", "precision": 2}),
                json!({"most": {"max": {"field": "n"}}, "centre": {"geo_centroid": {"field": "at"}}}),
            ),
        ),
        ("fine", grid(json!({"field": "at", "precision": fine, "size": 5}))),
        ("a precision as text", grid(json!({"field": "at", "precision": "3"}))),
        ("a fraction", grid(json!({"field": "at", "precision": 3.7}))),
        ("the largest", grid(json!({"field": "at", "size": "2", "shard_size": 100}))),
        ("in a box", grid(json!({"field": "at", "precision": 6, "bounds": helsinki}))),
        ("in a box by its sides", grid(json!({"field": "at", "bounds": {"top": 90, "left": 0, "bottom": 0, "right": 24.9}}))),
        ("in a box as text", grid(json!({"field": "at", "bounds": {"wkt": "BBOX(24, 25, 61, 60)"}}))),
        ("in a box across the date line", grid(json!({"field": "at", "precision": 2, "bounds": {"top_left": "80,100", "bottom_right": "-80,-100"}}))),
        ("in half a box", grid(json!({"field": "at", "precision": 1, "bounds": {"top_left": "61,24"}}))),
        ("a missing place", grid(json!({"field": "at", "precision": 1, "missing": "60.17,24.94"}))),
        ("no such field", grid(json!({"field": "nope"}))),
        ("no such field but a place", grid(json!({"field": "nope", "missing": "60.17,24.94"}))),
        (
            "with the first visit",
            with(
                kind,
                json!({"field": "at", "precision": 4, "size": 3}),
                json!({"first": {"top_hits": {"size": 1, "sort": ["x"], "_source": ["x"]}}}),
            ),
        ),
    ])
    .await
}

#[tokio::test]
async fn cells_by_geohash() {
    insta::assert_json_snapshot!(cells("geohash_grid", 9).await);
    let distance = answers([
        (
            "small",
            x(
                "geohash_grid",
                json!({"field": "at", "precision": "10km", "size": 3, "shard_size": 100}),
            ),
        ),
        (
            "too small",
            x("geohash_grid", json!({"field": "at", "precision": "1mm"})),
        ),
    ]);
    insta::assert_json_snapshot!(distance.await);
}

#[tokio::test]
async fn cells_by_map_tile() {
    insta::assert_json_snapshot!(cells("geotile_grid", 29).await);
}

#[tokio::test]
async fn rare_values() {
    let rare = |body| x("rare_terms", body);
    let shown = answers([
        ("seen once", rare(json!({"field": "n"}))),
        (
            "seen twice at most",
            with(
                "rare_terms",
                json!({"field": "tag", "max_doc_count": 2, "exclude": "u1.*"}),
                json!({"most": {"max": {"field": "n"}}}),
            ),
        ),
        ("numbers in a format", rare(json!({"field": "n", "format": "000", "include": [70, 71, 1]}))),
        ("booleans", rare(json!({"field": "ok", "max_doc_count": 30}))),
        ("dates", rare(json!({"field": "when", "max_doc_count": 4, "format": "yyyy-MM-dd"}))),
        ("addresses", rare(json!({"field": "ip", "include": ["10.0.0.9", "2001:db8::1", "192.168.0.1"]}))),
        ("a missing value", rare(json!({"field": "ip", "missing": "10.9.9.9", "max_doc_count": 10, "include": ["10.9.9.9"]}))),
        ("no such field", rare(json!({"field": "nope", "missing": "z"}))),
        ("a pattern and what it leaves out", rare(json!({"field": "tag", "max_doc_count": 3, "include": "u[1-3]", "exclude": "u2"}))),
        ("a coarser filter", rare(json!({"field": "n", "precision": 0.01, "include": [70, 1]}))),
        (
            "with their visit",
            with(
                "rare_terms",
                json!({"field": "n", "include": [70, 71]}),
                json!({"first": {"top_hits": {"size": 1, "_source": ["x"]}}}),
            ),
        ),
        ("in a path", json!({
            "x": {"rare_terms": {"field": "n", "include": [70, 71]}, "aggs": {"m": {"max": {"field": "x"}}}},
            "top": {"max_bucket": {"buckets_path": "x>m"}},
        })),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

/// Documents without a value count as one with the `missing` value: the hits of its bucket are among them.
#[rstest]
#[case::keyword("terms", json!({"field": "tag", "missing": "t1", "size": 50}))]
#[case::address("terms", json!({"field": "ip", "missing": "10.0.0.3", "size": 99}))]
#[case::rare("rare_terms", json!({"field": "ip", "missing": "10.0.0.250", "max_doc_count": 20}))]
#[case::numbers("histogram", json!({"field": "n", "interval": 10, "missing": 25}))]
#[case::addresses("ip_range", json!({"field": "ip", "missing": "10.0.1.7", "ranges": [{"to": "10.0.1.0"}, {"from": "10.0.1.0"}]}))]
#[case::rings(
    "geo_distance",
    json!({"field": "at", "missing": "60.17,24.94", "origin": "60.17,24.94", "unit": "km", "ranges": [{"to": 9}, {"from": 9}]})
)]
#[case::geohash("geohash_grid", json!({"field": "at", "missing": "60.17,24.94", "precision": 3}))]
#[case::tile("geotile_grid", json!({"field": "at", "missing": "60.17,24.94", "precision": 7}))]
#[case::cells_in_a_box("geotile_grid", json!({
    "field": "at", "precision": 7, "bounds": {"top_left": "60.25,24.8", "bottom_right": "60.1,25.1"},
}))]
#[tokio::test]
async fn hits_of_a_bucket_are_the_documents_it_counts(#[case] kind: &str, #[case] body: Value) {
    let aggs = with(kind, body, json!({"first": {"top_hits": {"size": 1}}}));

    let shown = answers([("x", aggs)]).await;

    let buckets = shown["x"]["x"]["buckets"].as_array().expect("buckets");
    assert!(!buckets.is_empty(), "{shown}");
    for bucket in buckets {
        let found = &bucket["first"]["hits"]["total"]["value"];
        assert_eq!(*found, bucket["doc_count"], "{bucket}");
    }
}
