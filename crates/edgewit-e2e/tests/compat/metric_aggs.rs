//! `percentile_ranks`, `median_absolute_deviation`, `weighted_avg`, `geo_bounds` and `geo_centroid`, the `format` of
//! numbers, and ordering buckets by a metric.
//! <https://docs.opensearch.org/3.10/aggregations/metric/index/>

use std::fmt::Write;

use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use crate::{
    call::call,
    filter_aggs::aggregated,
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index of two shards with 60 measurements. Not every one has each field, and some have two numbers.
async fn measurements() -> String {
    let index = unique_name("measurements");
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {
            "k": {"type": "keyword"}, "n": {"type": "long"}, "w": {"type": "integer"}, "d": {"type": "double"},
            "f": {"type": "float"}, "b": {"type": "boolean"}, "at": {"type": "date"}, "ip": {"type": "ip"},
            "g": {"type": "geo_point"},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let mut bulk = String::new();
    for i in 0..60_i32 {
        let k = ["a", "b", "c"][usize::try_from(i % 3).unwrap()];
        let mut doc = json!({
            "k": k,
            "f": f64::from(i * 31 % 97) / 7.0,
            "b": i % 5 < 2,
            "at": format!("2026-0{}-1{}", 1 + i % 4, i % 10),
            "ip": format!("10.0.0.{}", i % 9),
        });
        if i % 5 > 0 {
            doc["n"] = json!(i * 37 % 211);
        }
        if i % 11 == 0 {
            doc["n"] = json!([i * 37 % 211, i * 53 % 211]);
        }
        if i % 7 > 0 {
            doc["d"] = json!(f64::from(i * 71 % 503) / 16.0);
        }
        if i % 6 > 0 {
            doc["w"] = json!(1 + i % 4);
        }
        if i % 4 > 0 {
            doc["g"] =
                json!({"lat": f64::from(i * 29 % 120 - 60), "lon": f64::from(i * 41 % 340 - 170)});
        }
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{i}\"}}}}\n{doc}").unwrap();
    }
    let path = format!("/{index}/_bulk?refresh=true");
    let (status, answer) = call("POST", &path, Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    index
}

/// The answer to each of `requests`, aggregations by the name of what they show.
async fn answers(requests: impl IntoIterator<Item = (&str, Value)>) -> Value {
    let index = measurements().await;
    let mut shown = Map::new();
    for (name, aggs) in requests {
        let answer = aggregated(&index, &json!({"match_all": {}}), &aggs).await;
        shown.insert(name.to_owned(), answer);
    }
    delete_index_quietly(&index).await;
    Value::Object(shown)
}

/// The aggregation `x` of type `kind`.
fn x(kind: &str, body: &Value) -> Value {
    json!({"x": {kind: body}})
}

/// `aggs` in the buckets of `k`, by `order`.
fn by_k(order: &Value, aggs: &Value) -> Value {
    json!({"t": {"terms": {"field": "k", "order": order}, "aggs": aggs}})
}

#[tokio::test]
async fn ranks_of_values() {
    let ranks = |body: Value| x("percentile_ranks", &body);
    let shown = answers([
        ("sorted", ranks(json!({"field": "n", "values": [200, 10, 100.5]}))),
        ("around the values", ranks(json!({"field": "d", "values": [-1, 0, 31.375, 99]}))),
        ("a list", ranks(json!({"field": "n", "values": [100], "keyed": false, "format": "0.0"}))),
        ("texts and one number", ranks(json!({"field": "n", "values": "100"}))),
        ("a coarse digest", ranks(json!({"field": "d", "values": [10, 20], "tdigest": {"compression": 5}}))),
        ("a missing value", ranks(json!({"field": "n", "values": [3], "missing": 3}))),
        ("dates", ranks(json!({"field": "at", "values": [1_770_000_000_000_i64]}))),
        ("no values", ranks(json!({"field": "nope", "values": [3], "keyed": false}))),
        ("in buckets", by_k(&json!({"x.100": "desc"}), &ranks(json!({"field": "n", "values": [100]})))),
        (
            "in a path",
            json!({
                "t": {"terms": {"field": "k"}, "aggs": ranks(json!({"field": "n", "values": [100]}))},
                "best": {"max_bucket": {"buckets_path": "t>x[100.0]"}},
            }),
        ),
        ("none asked", ranks(json!({"field": "n"}))),
        ("an empty list", ranks(json!({"field": "n", "values": []}))),
        ("a keyword", ranks(json!({"field": "k", "values": [1]}))),
        ("a negative compression", ranks(json!({"field": "n", "values": [1], "tdigest": {"compression": -1}}))),
        ("an unknown option", ranks(json!({"field": "n", "values": [1], "tdigest": {"size": 1}}))),
        ("empty percents", x("percentiles", &json!({"field": "n", "percents": []}))),
        ("coarse percentiles", x("percentiles", &json!({"field": "d", "tdigest": {"compression": 10}}))),
        ("percents in order", x("percentiles", &json!({"field": "n", "percents": [90, 50], "format": "0.0"}))),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn distances_from_the_median() {
    let mad = |body: Value| x("median_absolute_deviation", &body);
    let shown = answers([
        ("long", mad(json!({"field": "n"}))),
        ("float", mad(json!({"field": "f"}))),
        ("coarse", mad(json!({"field": "d", "compression": 10}))),
        (
            "format and missing",
            mad(json!({"field": "d", "format": "0.0", "missing": 5})),
        ),
        ("no values", mad(json!({"field": "nope", "format": "0.0"}))),
        (
            "in buckets",
            by_k(&json!({"x": "desc"}), &mad(json!({"field": "d"}))),
        ),
        ("a date", mad(json!({"field": "at"}))),
        ("a boolean", mad(json!({"field": "b"}))),
        (
            "a compression of 0",
            mad(json!({"field": "n", "compression": 0})),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn weighted_averages() {
    let of = |value: Value, weight: Value| json!({"value": value, "weight": weight});
    let mean = |body: Value| x("weighted_avg", &body);
    let (n, w) = (json!({"field": "n"}), json!({"field": "w"}));
    let mut formatted = of(n.clone(), w.clone());
    formatted["format"] = json!("#,##0.00");
    let shown = answers([
        ("plain", mean(of(n.clone(), w.clone()))),
        (
            "missing values",
            mean(of(
                json!({"field": "n", "missing": 2}),
                json!({"field": "w", "missing": 3}),
            )),
        ),
        ("a format", mean(formatted)),
        ("no weights", mean(of(n.clone(), json!({"field": "nope"})))),
        (
            "only a missing value",
            mean(of(json!({"field": "nope", "missing": 2}), w.clone())),
        ),
        (
            "in buckets",
            by_k(&json!({"x.value": "asc"}), &mean(of(n.clone(), w.clone()))),
        ),
        ("two weights", mean(of(w.clone(), n.clone()))),
        ("a keyword", mean(of(json!({"field": "k"}), w.clone()))),
        (
            "a keyword as weight",
            mean(of(n.clone(), json!({"field": "k"}))),
        ),
        (
            "an unknown option",
            mean(of(json!({"field": "n", "boost": 1}), w.clone())),
        ),
        ("no field", mean(of(json!({"missing": 1}), w.clone()))),
        ("not an object", mean(of(json!("n"), w))),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn boxes_and_centres_of_points() {
    let bounds = |body: Value| x("geo_bounds", &body);
    let centre = |body: Value| x("geo_centroid", &body);
    let shown = answers([
        ("bounds", bounds(json!({"field": "g"}))),
        ("without wrapping", bounds(json!({"field": "g", "wrap_longitude": false}))),
        ("a missing point", bounds(json!({"field": "g", "missing": "80,10"}))),
        ("a missing geohash", bounds(json!({"field": "g", "missing": "zz"}))),
        ("no points", bounds(json!({"field": "nope"}))),
        ("only a missing point", bounds(json!({"field": "nope", "missing": "80,10"}))),
        ("centre", centre(json!({"field": "g"}))),
        ("centre of nothing", centre(json!({"field": "nope"}))),
        ("in buckets", by_k(&json!({"_key": "asc"}), &centre(json!({"field": "g"})))),
        (
            "in a path",
            json!({
                "t": {"terms": {"field": "k"}, "aggs": {"g": {"geo_bounds": {"field": "g"}}, "c": {"geo_centroid": {"field": "g"}}}},
                "top": {"max_bucket": {"buckets_path": "t>g.top"}},
                "lat": {"max_bucket": {"buckets_path": "t>c.lat"}},
            }),
        ),
        ("a number", bounds(json!({"field": "n"}))),
        ("a format", bounds(json!({"field": "g", "format": "0.0"}))),
        ("an order", by_k(&json!({"x.top": "asc"}), &bounds(json!({"field": "g"})))),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn numbers_in_a_format() {
    let on =
        |kind: &str, field: &str, format: &str| x(kind, &json!({"field": field, "format": format}));
    let shown = answers([
        ("avg", on("avg", "n", "#,##0.00")),
        ("min", on("min", "d", "0.0")),
        ("sum of nothing", on("sum", "nope", "0.0")),
        ("max of nothing", on("max", "nope", "0.0")),
        ("stats", on("stats", "n", "0.0")),
        ("extended_stats", on("extended_stats", "n", "0.0")),
        ("extended_stats of dates", x("extended_stats", &json!({"field": "at"}))),
        ("extended_stats of booleans", x("extended_stats", &json!({"field": "b"}))),
        ("value_count", on("value_count", "n", "0.0")),
        ("terms", x("terms", &json!({"field": "w", "format": "0.0"}))),
        ("histogram", x("histogram", &json!({"field": "n", "interval": 100, "format": "0.0"}))),
        ("histogram of booleans", x("histogram", &json!({"field": "b", "interval": 1, "keyed": true}))),
        (
            "histogram of dates",
            x("histogram", &json!({"field": "at", "interval": 8_640_000_000_i64, "format": "yyyy-MM-dd"})),
        ),
        (
            "range",
            x("range", &json!({"field": "n", "format": "#,##0.0", "ranges": [{"to": "1,000.5"}, {"from": 100}]})),
        ),
        ("exponents", on("avg", "n", "##0.0#E0")),
        ("every digit", on("avg", "n", "")),
        ("text around", on("avg", "n", "0.0 'ms'")),
        ("a malformed one", on("avg", "n", "0.0.0")),
        ("a boolean", on("avg", "b", "0.0")),
        ("a keyword", on("terms", "k", "0.0")),
        ("an ip", on("terms", "ip", "0.0")),
        ("not a text", x("avg", &json!({"field": "n", "format": 1}))),
        ("cardinality", on("cardinality", "n", "0.0")),
        (
            "composite",
            x("composite", &json!({"sources": [{"w": {"terms": {"field": "w", "format": "0.0"}}}]})),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_missing_value_of_an_unmapped_field_is_a_number() {
    let on = |kind: &str, missing: Value| x(kind, &json!({"field": "nope", "missing": missing}));
    let histogram = |missing: Value| {
        x(
            "histogram",
            &json!({"field": "nope", "interval": 100, "missing": missing}),
        )
    };
    let shown = answers([
        ("avg", on("avg", json!("7"))),
        ("avg of a word", on("avg", json!("seven"))),
        ("histogram", histogram(json!(250))),
        ("histogram of a word", histogram(json!("many"))),
        (
            "date_histogram",
            x(
                "date_histogram",
                &json!({"field": "nope", "fixed_interval": "1d", "missing": "2026-01-01"}),
            ),
        ),
        (
            "range bound",
            x("range", &json!({"field": "n", "ranges": [{"to": "many"}]})),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn buckets_by_a_metric() {
    let order = |path: &str, aggs: Value| {
        let mut request = by_k(&json!({path: "desc"}), &aggs);
        request["t"]["terms"]["size"] = json!(2);
        (path.to_owned(), request)
    };
    let stats = || x("stats", &json!({"field": "n"}));
    let one = || x("max", &json!({"field": "d"}));
    let filter = || json!({"f": {"filter": {"range": {"n": {"gt": 50}}}, "aggs": stats()}});
    let requests = [
        order("x.max", stats()),
        order("x[min]", stats()),
        order(
            "x.sum_of_squares",
            x("extended_stats", &json!({"field": "n"})),
        ),
        order("x.50", x("percentiles", &json!({"field": "d"}))),
        order("x.value", one()),
        order("f>x.avg", filter()),
        order("f.doc_count", filter()),
        order("x", stats()),
        order("x.std_deviation", stats()),
        order("x.51", x("percentiles", &json!({"field": "d"}))),
        order("x.max.min", stats()),
        order("x>y", stats()),
        order("x[max]", one()),
        order("f.count", filter()),
        order(
            "h",
            json!({"h": {"histogram": {"field": "n", "interval": 100}}}),
        ),
    ];
    let shown = answers(
        requests
            .iter()
            .map(|(path, aggs)| (path.as_str(), aggs.clone())),
    )
    .await;
    insta::assert_json_snapshot!(shown);
}
