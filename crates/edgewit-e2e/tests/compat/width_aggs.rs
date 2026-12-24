//! `auto_date_histogram` and `variable_width_histogram`, whose buckets are as wide as the values ask for.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/auto-interval-date-histogram/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/variable-width-histogram/>

use std::fmt::Write;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    bucket_aggs::{answers_of, with, x},
    call::call,
    index::{put_index, unique_name},
};

/// A fresh index of two shards with 100 readings over four days, each a few minutes to two hours after the one before.
/// One in ten has no time, `far` is years apart, and `twice` has two times a day apart.
async fn readings() -> String {
    let index = unique_name("readings");
    let date = json!({"type": "date"});
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {
            "at": date, "far": date, "twice": date, "day": {"type": "date", "format": "yyyy-MM-dd"},
            "x": {"type": "double"}, "n": {"type": "integer"}, "k": {"type": "keyword"},
            "o": {"type": "nested", "properties": {"at": date, "n": {"type": "integer"}}},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let mut bulk = String::new();
    let mut at = 1_700_000_000_000_i64;
    for i in 0..100_i32 {
        at += i64::from(i * i % 17 + 1) * 411_000;
        let mut doc = json!({
            "far": at + i64::from(i / 10) * 70_000_000_000,
            "twice": [at, at + 90_000_000],
            "day": format!("2024-0{}-{:02}", 1 + i / 20, 1 + i % 28),
            "x": f64::from(i * i) / 8.0,
            "n": i * 37 % 101,
            "k": format!("k{}", i % 3),
            "o": [{"at": at, "n": i}, {"at": at + 5000, "n": i * 3}],
        });
        if i % 10 < 9 {
            doc["at"] = json!(at);
        }
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{i}\"}}}}\n{doc}").unwrap();
    }
    let path = format!("/{index}/_bulk?refresh=true");
    let (status, answer) = call("POST", &path, Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    index
}

fn dates(body: Value) -> Value {
    x("auto_date_histogram", body)
}

fn widths(body: Value) -> Value {
    x("variable_width_histogram", body)
}

#[tokio::test]
async fn as_many_buckets_of_time_as_asked_for() {
    let buckets = |field: &str, count: usize| dates(json!({"field": field, "buckets": count}));
    let shown = answers_of(
        readings().await,
        [
            ("days", buckets("at", 5)),
            ("twelve hours", buckets("at", 10)),
            ("three hours", buckets("at", 40)),
            ("hours", buckets("at", 90)),
            ("years", buckets("far", 20)),
            ("five years", buckets("far", 6)),
            ("one", buckets("far", 1)),
            ("months", buckets("day", 6)),
            ("ten by default", dates(json!({"field": "at"}))),
            ("two times a document", buckets("twice", 12)),
            ("numbers are milliseconds", buckets("n", 3)),
            ("a field that is not there", buckets("none", 3)),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn how_the_buckets_of_time_show() {
    let shown = answers_of(
        readings().await,
        [
            (
                "a zone",
                dates(json!({"field": "at", "buckets": 5, "time_zone": "America/New_York"})),
            ),
            (
                "hours from UTC",
                dates(json!({"field": "at", "buckets": 6, "time_zone": -3})),
            ),
            (
                "a format",
                dates(json!({"field": "at", "buckets": "5", "format": "dd.MM."})),
            ),
            (
                "a value for those without one",
                dates(json!({"field": "at", "buckets": 9.9, "missing": "2023-11-30T00:00:00Z"})),
            ),
            (
                "no shorter than",
                dates(json!({"field": "at", "buckets": 90, "minimum_interval": "day"})),
            ),
            (
                "any interval",
                dates(json!({"field": "at", "buckets": 5, "minimum_interval": null})),
            ),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn inside_and_around_buckets_of_time() {
    let of = |buckets: usize| json!({"field": "at", "buckets": buckets});
    let inside = |aggs| with("auto_date_histogram", of(6), aggs);
    let sum = json!({"sum": {"field": "x"}});
    let shown = answers_of(
        readings().await,
        [
            (
                "metrics and buckets",
                inside(json!({
                    "sum": sum, "kinds": {"terms": {"field": "k"}}, "middle": {"percentiles": {"field": "x", "percents": [50]}},
                })),
            ),
            (
                "their documents",
                inside(json!({"best": {"top_hits": {"size": 1, "sort": ["n"], "_source": false}}})),
            ),
            (
                "one after the other",
                inside(json!({
                    "sum": sum,
                    "so_far": {"cumulative_sum": {"buckets_path": "sum"}},
                    "change": {"derivative": {"buckets_path": "sum", "unit": "hour"}},
                })),
            ),
            (
                "the largest",
                inside(
                    json!({"sum": sum, "top": {"bucket_sort": {"sort": [{"sum": "desc"}], "size": 2}}}),
                ),
            ),
            (
                "in terms",
                with(
                    "terms",
                    json!({"field": "k"}),
                    json!({"days": {"auto_date_histogram": of(4)}}),
                ),
            ),
            (
                "of objects",
                with(
                    "nested",
                    json!({"path": "o"}),
                    json!({"days": {"auto_date_histogram": {"field": "o.at", "buckets": 5}}}),
                ),
            ),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn refused_buckets_of_time() {
    let at = |name: &str, value: Value| {
        let mut body = json!({"field": "at"});
        body[name] = value;
        dates(body)
    };
    let shown = answers_of(
        readings().await,
        [
            ("none", at("buckets", json!(0))),
            ("a text", at("buckets", json!("x"))),
            ("a list", at("buckets", json!([1]))),
            ("too many", at("buckets", json!(2185))),
            (
                "too many months",
                dates(json!({"field": "at", "buckets": 21846, "minimum_interval": "month"})),
            ),
            ("a number for an interval", at("minimum_interval", json!(3))),
            ("a zone that is not there", at("time_zone", json!("Nope"))),
            ("a zone too far", at("time_zone", json!("+25:00"))),
            ("a list of zones", at("time_zone", json!([1]))),
            ("an unknown option", at("keyed", json!(true))),
            ("no field", dates(json!({"buckets": 3}))),
            ("words", dates(json!({"field": "k"}))),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn numbers_close_together() {
    let shown = answers_of(
        readings().await,
        [
            ("ten by default", widths(json!({"field": "x"}))),
            ("three", widths(json!({"field": "n", "buckets": 3}))),
            ("one", widths(json!({"field": "n", "buckets": 1}))),
            (
                "few clusters",
                widths(json!({"field": "n", "buckets": 4, "shard_size": 7})),
            ),
            (
                "few numbers at first",
                widths(json!({"field": "x", "buckets": 4, "shard_size": 8, "initial_buffer": 11})),
            ),
            (
                "a format",
                widths(json!({"field": "x", "buckets": 2, "format": "0.0"})),
            ),
            (
                "a value for those without one",
                widths(json!({"field": "none", "buckets": 2, "missing": 7})),
            ),
            (
                "a field that is not there",
                widths(json!({"field": "none", "buckets": 2})),
            ),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn inside_and_around_numbers_close_together() {
    let three = json!({"field": "x", "buckets": 3});
    let inside = json!({"widths": {"variable_width_histogram": three}});
    let below = json!([{"to": 500}]);
    let shown = answers_of(
        readings().await,
        [
            (
                "metrics and buckets",
                with(
                    "variable_width_histogram",
                    three,
                    json!({"sum": {"sum": {"field": "x"}}, "kinds": {"terms": {"field": "k"}}}),
                ),
            ),
            (
                "in a filter",
                with("filter", json!({"term": {"k": "k0"}}), inside.clone()),
            ),
            (
                "in one range",
                with(
                    "range",
                    json!({"field": "x", "ranges": below}),
                    inside.clone(),
                ),
            ),
            (
                "in two ranges",
                with(
                    "range",
                    json!({"field": "x", "ranges": [{"to": 500}, {"from": 500}]}),
                    inside.clone(),
                ),
            ),
            ("in terms", with("terms", json!({"field": "k"}), inside)),
            (
                "of objects",
                with(
                    "nested",
                    json!({"path": "o"}),
                    json!({"widths": {"variable_width_histogram": {"field": "o.n", "buckets": 3}}}),
                ),
            ),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn refused_widths() {
    let shown = answers_of(
        readings().await,
        [
            ("none", widths(json!({"field": "x", "buckets": 0}))),
            (
                "one cluster",
                widths(json!({"field": "x", "shard_size": 1})),
            ),
            (
                "no number at first",
                widths(json!({"field": "x", "initial_buffer": 0})),
            ),
            (
                "fewer numbers than buckets",
                widths(json!({"field": "x", "initial_buffer": 5})),
            ),
            (
                "fewer clusters than buckets",
                widths(json!({"field": "x", "shard_size": 12})),
            ),
            ("too many", widths(json!({"field": "x", "buckets": 70000}))),
            (
                "an unknown option",
                widths(json!({"field": "x", "keyed": true})),
            ),
            ("dates", widths(json!({"field": "at"}))),
            ("words", widths(json!({"field": "k"}))),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}
