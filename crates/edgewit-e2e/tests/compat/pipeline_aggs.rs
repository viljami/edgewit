//! Pipeline aggregations: those that sum up the buckets beside them, and those that change the buckets around them.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/index/>

use serde_json::{Map, Value, json};

use crate::{call::call, filter_aggs::index, index::delete_index_quietly};

/// The answers to `requests`, each a name and `aggs`: the aggregations, or the status and the errors, from the outer one to
/// its cause. The reason shows where Edgewit has the same: not that of a Java error or a script.
pub async fn answers<const N: usize>(requests: [(&str, Value); N]) -> Value {
    let index = index().await;
    let mut answers = Map::new();
    for (name, aggs) in requests {
        let body = json!({"size": 0, "aggs": aggs}).to_string();
        let (status, mut answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        let shown = if status.is_success() {
            answer["aggregations"].take()
        } else {
            json!(format!("{} {}", status.as_u16(), errors(&answer["error"])))
        };
        answers.insert(name.to_owned(), shown);
    }
    delete_index_quietly(&index).await;
    Value::Object(answers)
}

pub fn errors(error: &Value) -> String {
    let kind = error["type"].as_str().unwrap_or_default();
    let reason = match kind {
        "script_exception" | "class_cast_exception" | "null_pointer_exception" => "",
        _ => error["reason"].as_str().unwrap_or_default(),
    };
    let cause = if error["caused_by"].is_object() {
        format!(" < {}", errors(&error["caused_by"]))
    } else {
        String::new()
    };
    format!("{kind} {reason}{cause}")
}

/// `terms` on `k` with the sum `s` of `n` and `subs` in each bucket.
pub fn terms(subs: &Value) -> Value {
    json!({"terms": {"field": "k"}, "aggs": with_sum(subs)})
}

/// A `histogram` of `n`, which has gaps, with the same.
pub fn histogram(subs: &Value) -> Value {
    json!({"histogram": {"field": "n", "interval": 2}, "aggs": with_sum(subs)})
}

pub fn with_sum(subs: &Value) -> Value {
    let mut all = subs.as_object().cloned().unwrap_or_default();
    all.insert("s".into(), json!({"sum": {"field": "n"}}));
    Value::Object(all)
}

/// The requests for `kind` over the sum of each `terms` bucket: as it is, over the counts, with a format, with zeros for
/// gaps and without buckets.
fn sibling(kind: &str) -> [(&'static str, Value); 5] {
    let none = json!({});
    let beside = |buckets: Value, options: Value| {
        let mut shown = Map::new();
        shown.insert("b".into(), buckets);
        shown.insert("a".into(), json!({kind: options}));
        Value::Object(shown)
    };
    [
        ("sums", beside(terms(&none), json!({"buckets_path": "b>s"}))),
        (
            "counts",
            beside(terms(&none), json!({"buckets_path": "b>_count"})),
        ),
        (
            "format",
            beside(
                histogram(&none),
                json!({"buckets_path": "b>s", "format": "#,##0.00"}),
            ),
        ),
        (
            "gaps as zeros",
            beside(
                histogram(&none),
                json!({"buckets_path": "b>s", "gap_policy": "insert_zeros"}),
            ),
        ),
        (
            "no buckets",
            beside(
                json!({"terms": {"field": "zz"}, "aggs": with_sum(&none)}),
                json!({"buckets_path": "b>s"}),
            ),
        ),
    ]
}

/// Only the sibling's results: the buckets are those of every other test.
async fn sibling_results(kind: &str) -> Value {
    let mut shown = answers(sibling(kind)).await;
    for answer in shown.as_object_mut().into_iter().flat_map(Map::values_mut) {
        *answer = answer["a"].take();
    }
    shown
}

#[tokio::test]
async fn min_and_max_name_their_buckets() {
    let max = sibling_results("max_bucket").await;
    assert_eq!(max["sums"], json!({"value": 6.0, "keys": ["apple"]}));
    let shown = json!({"min": sibling_results("min_bucket").await, "max": max});
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn avg_and_sum_over_buckets() {
    let sum = sibling_results("sum_bucket").await;
    assert_eq!(sum["no buckets"], json!({"value": 0.0}));
    let shown = json!({"avg": sibling_results("avg_bucket").await, "sum": sum});
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn stats_over_buckets() {
    insta::assert_json_snapshot!(sibling_results("stats_bucket").await);
}

#[tokio::test]
async fn extended_stats_over_buckets() {
    insta::assert_json_snapshot!(sibling_results("extended_stats_bucket").await);
}

#[tokio::test]
async fn percentiles_over_buckets_are_values_of_buckets() {
    let mut shown = sibling_results("percentiles_bucket").await;
    let beside =
        |options: Value| json!({"b": terms(&json!({})), "a": {"percentiles_bucket": options}});
    let options = answers([
        (
            "percents",
            beside(json!({"buckets_path": "b>s", "percents": [10, 50.5, "99"]})),
        ),
        (
            "a list",
            beside(json!({"buckets_path": "b>s", "keyed": false, "format": "0.0"})),
        ),
    ])
    .await;
    shown["percents"] = options["percents"]["a"].clone();
    shown["a list"] = options["a list"]["a"].clone();
    insta::assert_json_snapshot!(shown);
}

/// Every kind of multi-bucket aggregation gives its keys as text, and a path may go through one bucket to a value.
#[tokio::test]
async fn a_path_leads_through_aggregations() {
    let none = json!({});
    let max = |path: &str| json!({"max_bucket": {"buckets_path": path}});
    let filters = json!({"filters": {"filters": {"red": {"match": {"t": "red"}}, "all": {"match_all": {}}}},
        "aggs": with_sum(&none)});
    let anonymous = json!({"filters": {"filters": [{"match_all": {}}, {"match": {"t": "red"}}]}});
    let ranges = json!({"range": {"field": "n", "ranges": [{"to": 2}, {"from": 2}]}});
    let days =
        json!({"date_histogram": {"field": "at", "calendar_interval": "day", "format": "dd.MM."}});
    let keyed = json!({"histogram": {"field": "n", "interval": 2, "keyed": true}});
    let pairs = json!({"multi_terms": {"terms": [{"field": "k"}, {"field": "n"}]}});
    let mut shown = answers([
        ("filters", json!({"b": filters, "a": max("b>s")})),
        ("anonymous filters", json!({"b": anonymous, "a": max("b>_count")})),
        ("range", json!({"b": ranges, "a": max("b>_count")})),
        ("date_histogram", json!({"b": days, "a": max("b>_count")})),
        ("keyed", json!({"b": keyed, "a": max("b>_count")})),
        ("multi_terms", json!({"b": pairs, "a": max("b>_count")})),
        ("key", json!({"b": histogram(&none), "a": max("b>_key")})),
        (
            "stats",
            json!({"b": terms(&json!({"x": {"stats": {"field": "n"}}})), "a": max("b>x.min")}),
        ),
        (
            "extended_stats",
            json!({"b": terms(&json!({"x": {"extended_stats": {"field": "n"}}})), "a": max("b>x[std_upper]")}),
        ),
        (
            "percentiles",
            json!({"b": terms(&json!({"x": {"percentiles": {"field": "n", "percents": [50]}}})),
                "a": max("b>x.50")}),
        ),
        (
            "a named bucket",
            json!({"b": terms(&json!({"x": filters})), "a": max("b>x['red']>s")}),
        ),
        (
            "a single bucket",
            json!({"b": terms(&json!({"x": {"filter": {"match": {"t": "red"}}, "aggs": with_sum(&none)}})),
                "a": max("b>x>s")}),
        ),
        (
            "how many buckets",
            json!({"b": terms(&json!({"x": {"terms": {"field": "n"}}})), "a": max("b>x._bucket_count")}),
        ),
        (
            "a pipeline inside",
            json!({"b": histogram(&json!({"x": {"cumulative_sum": {"buckets_path": "s"}}})), "a": max("b>x")}),
        ),
        (
            "before its buckets, with meta",
            json!({"a": {"max_bucket": {"buckets_path": ["b>s", "b>_count"]}, "meta": {"unit": "kg"}},
                "b": terms(&none)}),
        ),
    ])
    .await;
    for answer in shown.as_object_mut().into_iter().flat_map(Map::values_mut) {
        *answer = answer["a"].take();
    }
    insta::assert_json_snapshot!(shown);
}

/// A sibling in a bucket sums up the buckets there, and a parent reads it.
#[tokio::test]
async fn a_sibling_inside_buckets_feeds_a_parent() {
    let none = json!({});
    let inner = json!({
        "b": terms(&none), "best": {"stats_bucket": {"buckets_path": "b>s"}},
        "change": {"derivative": {"buckets_path": "best.max"}},
    });
    let shown = answers([
        ("histogram", json!({"h": histogram(&inner)})),
        (
            "filter",
            json!({"f": {"filter": {"match": {"t": "fruit"}}, "aggs": {
                "b": terms(&none), "sum": {"sum_bucket": {"buckets_path": "b>s"}}}}}),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

fn sort(options: &Value) -> Value {
    json!({"b": terms(&json!({"x": {"bucket_sort": options}}))})
}

#[tokio::test]
async fn bucket_sort_orders_and_cuts() {
    let shown = answers([
        ("descending", sort(&json!({"sort": [{"s": {"order": "desc"}}]}))),
        ("short forms", sort(&json!({"sort": ["_count", {"s": "desc"}], "size": 3}))),
        ("by key", sort(&json!({"sort": {"_key": "desc"}, "from": 1, "size": 2}))),
        ("only a page", sort(&json!({"from": 1, "size": 1}))),
        ("past the end", sort(&json!({"from": 50}))),
        (
            "gaps are left out",
            json!({"b": histogram(&json!({"x": {"bucket_sort": {"sort": [{"s": "asc"}]}}}))}),
        ),
        (
            "gaps as zeros",
            json!({"b": histogram(&json!({"x": {"bucket_sort": {"sort": ["s"], "gap_policy": "insert_zeros"}}}))}),
        ),
        (
            "a missing value last",
            json!({"b": terms(&json!({"m": {"max": {"field": "d"}},
                "x": {"bucket_sort": {"sort": [{"m": "desc"}, {"_key": "asc"}]}}}))}),
        ),
    ])
    .await;
    assert_eq!(
        shown["descending"]["b"]["buckets"][0]["key"],
        json!("apple")
    );
    insta::assert_json_snapshot!(shown);
}

/// What works on the buckets later sees those a `bucket_sort` or `bucket_selector` left, in their order.
#[tokio::test]
async fn pipelines_run_in_the_order_of_their_paths() {
    let inner = json!({
        "total": {"cumulative_sum": {"buckets_path": "s"}},
        "cut": {"bucket_selector": {"buckets_path": {"t": "total"}, "script": "params.t > -4"}},
        "next": {"derivative": {"buckets_path": "total"}},
        "sort": {"bucket_sort": {"sort": [{"_key": "desc"}]}},
        "after": {"cumulative_sum": {"buckets_path": "_count"}},
    });
    let shown = answers([(
        "all",
        json!({"h": histogram(&inner), "left": {"sum_bucket": {"buckets_path": "h>_count"}}}),
    )])
    .await;
    insta::assert_json_snapshot!(shown);
}

/// The other kinds of buckets: a page of `composite` keeps its `after_key`, and `top_hits` those of its bucket.
#[tokio::test]
async fn every_kind_of_buckets_sorts_and_selects() {
    let best = json!({"top_hits": {"size": 1, "_source": false, "sort": [{"n": "desc"}]}});
    let sorted = with_sum(&json!({"x": {"bucket_sort": {"sort": [{"s": "desc"}]}}, "best": best}));
    let selected = with_sum(&json!({
        "x": {"bucket_selector": {"buckets_path": "s", "script": "params._value > 6"}}, "best": best}));
    let sources = json!([{"flag": {"terms": {"field": "b"}}}, {"k": {"terms": {"field": "k", "order": "desc"}}}]);
    let by_key = with_sum(&json!({"x": {"bucket_sort": {"sort": [{"_key": "desc"}], "size": 2}}}));
    let ranges = json!([{"to": 2}, {"from": 2}]);
    let filters = json!([{"match": {"t": "red"}}, {"match_all": {}}]);
    let shown = answers([
        (
            "range sorts",
            json!({"b": {"range": {"field": "n", "ranges": ranges}, "aggs": sorted}}),
        ),
        (
            "range selects",
            json!({"b": {"range": {"field": "n", "ranges": ranges}, "aggs": selected}}),
        ),
        (
            "filters sorts",
            json!({"b": {"filters": {"filters": filters}, "aggs": sorted}}),
        ),
        (
            "filters selects",
            json!({"b": {"filters": {"filters": filters}, "aggs": selected}}),
        ),
        (
            "composite",
            json!({"b": {"composite": {"sources": sources, "size": 3}, "aggs": by_key}}),
        ),
        (
            "multi_terms",
            json!({"b": {"multi_terms": {"terms": [{"field": "k"}, {"field": "n"}]},
                "aggs": with_sum(&json!({"x": {"bucket_sort": {"sort": ["s"], "size": 2}}}))}}),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown, {".**._index" => "[index]"});
}

/// A script in each bucket of a `terms`, as the value it gives.
async fn scripts<const N: usize>(kind: &str, sources: [Value; N]) -> Vec<Value> {
    let index = index().await;
    let mut shown = Vec::new();
    for source in sources {
        let paths = json!({"s": "s", "c": "_count"});
        let x = json!({kind: {"buckets_path": paths, "script": source}});
        let body = json!({"size": 0, "aggs": {"b": terms(&json!({"x": x}))}}).to_string();
        let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        let found = match answer["aggregations"]["b"]["buckets"].as_array() {
            Some(buckets) => {
                let line = buckets.iter().map(|bucket| {
                    let value = bucket
                        .get("x")
                        .map_or("-".to_owned(), |x| x["value"].to_string());
                    format!("{}: {value}", bucket["key"].as_str().unwrap_or_default())
                });
                line.collect::<Vec<_>>().join(", ")
            }
            None => format!("{} {}", status.as_u16(), errors(&answer["error"])),
        };
        shown.push(json!({"script": source, "buckets": found}));
    }
    delete_index_quietly(&index).await;
    shown
}

#[tokio::test]
async fn bucket_script_computes() {
    let expression = |source: &str| json!({"source": source, "lang": "expression"});
    let shown = scripts(
        "bucket_script",
        [
            json!("params.s / params.c"),
            json!("params['s'] - 1"),
            json!("5 / 2 * params.c"),
            json!({"source": "params.k / 2 + params.c", "params": {"k": 3}}),
            json!("params.c > 1 ? params.s : 0"),
            json!("if (params.s < 0) { return 0 } return params.s;"),
            json!("if (params.s < 0) { return 0 }"),
            json!("Math.round(params.s / 7 * 100) / 100.0"),
            json!("Math.max(params.s, 2) + Math.abs(-1)"),
            json!("params.c / 0"),
            json!("params.nope"),
            json!("params.nope + 1"),
            json!("params.c > 1"),
            json!({"source": "1 / (params.k - 3)", "params": {"k": 3}}),
            expression("s * 2 + c / 2"),
            expression("max(s, 2) * (c > 1)"),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn bucket_selector_keeps_what_its_script_says() {
    let shown = scripts(
        "bucket_selector",
        [
            json!("params.s > 1"),
            json!("params.s >= 2 && params.c != 2"),
            json!("params.s == 2 || !(params.c < 2)"),
            json!({"source": "params.s > params.least", "params": {"least": 1.5}}),
            json!("params.nope == null"),
            json!("false"),
            json!("params.s"),
            json!("params.nope > 1"),
            json!({"source": "s > c", "lang": "expression"}),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn parents_of_a_histogram_with_gaps() {
    let one = |kind: &str, options: Value| json!({"h": histogram(&json!({"x": {kind: options}}))});
    let mut shown = answers([
        ("serial_diff", one("serial_diff", json!({"buckets_path": "s"}))),
        ("a lag of two", one("serial_diff", json!({"buckets_path": "s", "lag": 2, "format": "0.0"}))),
        (
            "gaps as zeros",
            one("serial_diff", json!({"buckets_path": "s", "gap_policy": "insert_zeros"})),
        ),
        ("derivative", one("derivative", json!({"buckets_path": "s", "format": "0.00", "unit": "1ms"}))),
        ("cumulative_sum", one("cumulative_sum", json!({"buckets_path": "s", "format": "0.0#"}))),
        ("moving_avg", one("moving_avg", json!({"buckets_path": "s", "window": 2, "format": "0.0"}))),
        (
            "moving_fn",
            one(
                "moving_fn",
                json!({"buckets_path": "s", "window": 2, "script": "MovingFunctions.sum(values)", "format": "0.0"}),
            ),
        ),
    ])
    .await;
    for answer in shown.as_object_mut().into_iter().flat_map(Map::values_mut) {
        let buckets = answer["h"]["buckets"].as_array().cloned();
        let values = buckets
            .unwrap_or_default()
            .into_iter()
            .map(|mut bucket| bucket["x"].take());
        *answer = values.collect();
    }
    insta::assert_json_snapshot!(shown);
}
