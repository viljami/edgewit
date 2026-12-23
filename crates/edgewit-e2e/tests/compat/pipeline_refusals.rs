//! The pipeline aggregations that OpenSearch refuses, when it reads them and when they run.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/index/>

use serde_json::{Value, json};

use crate::pipeline_aggs::{answers, histogram, terms, with_sum};

#[tokio::test]
async fn pipelines_that_do_not_fit_are_refused() {
    let none = json!({});
    let max = |path: &str| json!({"max_bucket": {"buckets_path": path}});
    let count = |kind: &str| json!({kind: {"buckets_path": "_count"}});
    let filter = json!({"filter": {"match_all": {}}, "aggs": with_sum(&none)});
    let composite = json!({"composite": {"sources": [{"k": {"terms": {"field": "k"}}}]}, "aggs": with_sum(&none)});
    let script =
        |path: &str| json!({"bucket_script": {"buckets_path": {"a": path}, "script": "params.a"}});
    let shown = answers([
        ("no such aggregation", json!({"a": max("q>s")})),
        ("none inside", json!({"b": terms(&none), "a": max("b>q")})),
        ("a metric", json!({"b": {"sum": {"field": "n"}}, "a": max("b")})),
        ("a single bucket", json!({"b": filter, "a": max("b>s")})),
        ("a composite", json!({"b": composite, "a": max("b>s")})),
        ("another sibling", json!({"b": terms(&none), "a": max("b>s"), "c": max("a")})),
        ("a bucket first", json!({"b": terms(&none), "a": max("b['apple']>s")})),
        ("a circle", json!({"b": terms(&json!({"x": script("y"), "y": script("x")}))})),
        ("no buckets around", json!({"x": count("bucket_script")})),
        ("no buckets to sort", json!({"x": {"bucket_sort": {"size": 1}}})),
        ("no histogram around", json!({"b": terms(&json!({"x": count("serial_diff")})), "y": count("derivative")})),
        (
            "a histogram without gaps",
            json!({"h": {"histogram": {"field": "n", "interval": 2, "min_doc_count": 1},
                "aggs": {"x": count("moving_avg")}}}),
        ),
        ("nothing to sort", json!({"b": terms(&json!({"x": {"bucket_sort": {}}}))})),
        ("an empty path", json!({"b": terms(&none), "a": max("")})),
        ("an empty step", json!({"b": terms(&none), "a": max("b>[x]")})),
        (
            "sub-aggregations",
            json!({"b": terms(&none), "a": {"max_bucket": {"buckets_path": "b>s"}, "aggs": with_sum(&none)}}),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn bodies_that_do_not_parse_are_refused() {
    let beside = |kind: &str, options: Value| json!({"b": terms(&json!({})), "a": {kind: options}});
    let inside =
        |kind: &str, options: Value| json!({"h": histogram(&json!({"x": {kind: options}}))});
    let path = "b>s";
    let shown = answers([
        ("no path", beside("max_bucket", json!({}))),
        (
            "a number as path",
            beside("max_bucket", json!({"buckets_path": 1})),
        ),
        (
            "an unknown field",
            beside("sum_bucket", json!({"buckets_path": path, "x": 1})),
        ),
        (
            "a gap policy",
            beside(
                "avg_bucket",
                json!({"buckets_path": path, "gap_policy": "zz"}),
            ),
        ),
        ("a list as body", beside("max_bucket", json!([]))),
        (
            "sigma below 0",
            beside(
                "extended_stats_bucket",
                json!({"buckets_path": path, "sigma": -1}),
            ),
        ),
        (
            "percents above 100",
            beside(
                "percentiles_bucket",
                json!({"buckets_path": path, "percents": [101]}),
            ),
        ),
        (
            "a lag of 0",
            inside("serial_diff", json!({"buckets_path": "s", "lag": 0})),
        ),
        (
            "a lag as text",
            inside("serial_diff", json!({"buckets_path": "s", "lag": "2"})),
        ),
        ("no path for serial_diff", inside("serial_diff", json!({}))),
        ("no path for derivative", inside("derivative", json!({}))),
        (
            "no path for cumulative_sum",
            inside("cumulative_sum", json!({})),
        ),
        ("no path for moving_avg", inside("moving_avg", json!({}))),
        (
            "an unknown model",
            inside("moving_avg", json!({"buckets_path": "s", "model": "zz"})),
        ),
        (
            "no window",
            inside("moving_fn", json!({"buckets_path": "s", "script": "1"})),
        ),
        (
            "no script",
            inside("bucket_selector", json!({"buckets_path": "s"})),
        ),
        (
            "no path to select",
            inside("bucket_selector", json!({"script": "true"})),
        ),
        (
            "a field of bucket_selector",
            inside(
                "bucket_selector",
                json!({"buckets_path": "s", "script": "true", "z": 1}),
            ),
        ),
        (
            "a field of bucket_sort",
            inside("bucket_sort", json!({"z": 1})),
        ),
        (
            "a path as sort",
            inside("bucket_sort", json!({"sort": "s"})),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

/// Some paths show what they lead to only once the buckets are there.
#[tokio::test]
async fn paths_to_no_number_fail_the_search() {
    let none = json!({});
    let max = |path: &str| json!({"max_bucket": {"buckets_path": path}});
    let inner = json!({"st": {"stats": {"field": "n"}}, "u": {"terms": {"field": "n"}}});
    let to = |path: &str| json!({"b": terms(&inner), "a": max(path)});
    let sort = json!({"x": {"bucket_sort": {"size": 1}}});
    let missing =
        json!({"d": {"derivative": {"buckets_path": "s"}}, "x": {"bucket_sort": {"sort": ["d"]}}});
    let shown = answers([
        ("several values", to("b>st")),
        ("buckets", to("b>u")),
        ("values of buckets", to("b>u>_count")),
        ("a text", to("b>_key")),
        ("a bucket", to("b")),
        ("a value a sum has not", to("b>s.foo")),
        ("a time", json!({"h": {"date_histogram": {"field": "at", "calendar_interval": "day"}}, "a": max("h>_key")})),
        ("one bucket to sort", json!({"f": {"filter": {"match_all": {}}, "aggs": sort}})),
        ("nothing to sort by", json!({"h": histogram(&missing)})),
        ("the same without an error", json!({"h": histogram(&none), "a": max("h>s")})),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}
