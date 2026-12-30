use rstest::rstest;
use serde_json::{Value, json};

use super::{arrange, run};
use crate::{
    aggs::request::{self, Agg},
    error::{ErrorKind, IndexError},
    json_tree,
    scripts::Shelf,
};

/// The aggregations of `body`, checked and in the order they run in.
fn arranged(body: &Value) -> Result<Vec<Agg>, IndexError> {
    let node = json_tree::parse(&json!({"aggs": body}).to_string()).unwrap();
    let mut aggs = request::parse(&node.fields().unwrap()[0])?;
    arrange(&mut aggs)?;
    Ok(aggs)
}

/// `rendered`, the results of the other aggregations of `body`, once its pipelines ran.
fn ran(body: &Value, mut rendered: Value) -> Result<Value, IndexError> {
    let aggs = arranged(body)?;
    run(
        (&aggs, &[]),
        rendered.as_object_mut().unwrap(),
        &Shelf::default(),
    )?;
    Ok(rendered)
}

/// A histogram `h` of the sum `s`, with `subs`.
fn histogram(subs: &Value) -> Value {
    let mut all = subs.clone();
    all["s"] = json!({"sum": {"field": "n"}});
    json!({"h": {"histogram": {"field": "n", "interval": 1}, "aggs": all}})
}

/// Its buckets, from 0, with these sums; `null` for an empty one.
fn buckets(sums: &[Option<f64>]) -> Value {
    let buckets = sums.iter().zip(0_u32..).map(|(sum, key)| {
        json!({"key": f64::from(key), "doc_count": u8::from(sum.is_some()), "s": {"value": sum.unwrap_or(0.0)}})
    });
    json!({"h": {"buckets": buckets.collect::<Vec<_>>()}})
}

/// The values `x` of each bucket after the pipeline `x`, [`NONE`] where it shows none.
fn values(x: &Value, sums: &[Option<f64>]) -> Vec<Value> {
    let shown = ran(&histogram(&json!({"x": x})), buckets(sums)).unwrap();
    let buckets = shown["h"]["buckets"].as_array().unwrap();
    let value = |bucket: &Value| bucket.get("x").map_or(NONE, |x| x["value"].clone());
    buckets.iter().map(value).collect()
}

const GAP: [Option<f64>; 5] = [Some(1.0), Some(4.0), None, Some(10.0), Some(12.0)];

fn is(value: f64) -> Value {
    json!(value)
}

const NULL: Value = Value::Null;
/// Shown for a bucket without the value.
const NONE: Value = Value::Bool(false);

#[rstest]
#[case::derivative(json!({"derivative": {"buckets_path": "s"}}), [NONE, is(3.0), NULL, NULL, is(2.0)])]
#[case::derivative_with_zeros(
    json!({"derivative": {"buckets_path": "s", "gap_policy": "insert_zeros"}}),
    [NONE, is(3.0), is(-4.0), is(10.0), is(2.0)]
)]
#[case::derivative_of_the_counts(
    json!({"derivative": {"buckets_path": "_count"}}),
    [NONE, is(0.0), is(-1.0), is(1.0), is(0.0)]
)]
#[case::cumulative_sum(
    json!({"cumulative_sum": {"buckets_path": "s"}}),
    [is(1.0), is(5.0), is(5.0), is(15.0), is(27.0)]
)]
#[case::serial_diff(json!({"serial_diff": {"buckets_path": "s"}}), [NONE, is(3.0), NONE, NONE, is(2.0)])]
#[case::serial_diff_over_a_gap(
    json!({"serial_diff": {"buckets_path": "s", "lag": 2}}),
    [NONE, NONE, NONE, is(6.0), NONE]
)]
#[case::serial_diff_past_the_start(json!({"serial_diff": {"buckets_path": "s", "lag": 9}}), [NONE, NONE, NONE, NONE, NONE])]
#[case::simple_average(
    json!({"moving_avg": {"buckets_path": "s", "window": 2}}),
    [NONE, is(1.0), NONE, is(2.5), is(7.0)]
)]
#[case::a_window_as_grafana_sends_it(
    json!({"moving_avg": {"buckets_path": "s", "window": "2"}}),
    [NONE, is(1.0), NONE, is(2.5), is(7.0)]
)]
#[case::linear_average(
    json!({"moving_avg": {"buckets_path": "s", "window": 2, "model": "linear"}}),
    [NONE, is(0.5), NONE, is(2.25), is(6.0)]
)]
#[case::exponential_average(
    json!({"moving_avg": {"buckets_path": "s", "window": 2, "model": "ewma", "settings": {"alpha": 0.5}}}),
    [NONE, is(1.0), NONE, is(2.5), is(7.0)]
)]
#[case::moving_function(
    json!({"moving_fn": {"buckets_path": "s", "window": 2, "script": "MovingFunctions.sum(values)"}}),
    [is(0.0), is(1.0), NONE, is(5.0), is(14.0)]
)]
#[case::shifted_moving_function(
    json!({"moving_fn": {"buckets_path": "s", "window": 2, "shift": 1, "script": "MovingFunctions.sum(values)"}}),
    [is(1.0), is(5.0), NONE, is(14.0), is(22.0)]
)]
#[case::bucket_script(
    json!({"bucket_script": {"buckets_path": {"a": "s", "k": "_key"}, "script": "params.a * params.k"}}),
    [is(0.0), is(4.0), NONE, is(30.0), is(48.0)]
)]
#[case::bucket_script_with_zeros(
    json!({"bucket_script": {"buckets_path": ["s", "_count"], "script": "params._value0 + params._value1", "gap_policy": "insert_zeros"}}),
    [is(2.0), is(5.0), is(0.0), is(11.0), is(13.0)]
)]
fn a_parent_adds_a_value_to_each_bucket(#[case] x: Value, #[case] expected: [Value; 5]) {
    assert_eq!(values(&x, &GAP), expected);
}

#[test]
fn a_derivative_by_unit_and_in_a_format() {
    let x = json!({"derivative": {"buckets_path": "s", "unit": "2ms", "format": "0.00"}, "meta": {"m": 1}});
    let shown = ran(&histogram(&json!({"x": x})), buckets(&GAP)).unwrap();
    assert_eq!(
        shown["h"]["buckets"][1]["x"],
        json!({"value": 3.0, "value_as_string": "3.00", "normalized_value": 6.0, "normalized_value_as_string": "6.00",
            "meta": {"m": 1}})
    );
    assert_eq!(
        shown["h"]["buckets"][2]["x"],
        json!({"value": null, "normalized_value": null, "meta": {"m": 1}})
    );
}

/// The keys of the buckets the pipeline `x` leaves, in order.
fn keys(x: &Value, sums: &[Option<f64>]) -> Vec<f64> {
    let shown = ran(&histogram(&json!({"x": x})), buckets(sums)).unwrap();
    let buckets = shown["h"]["buckets"].as_array().unwrap();
    let key = |bucket: &Value| bucket["key"].as_f64().unwrap();
    buckets.iter().map(key).collect()
}

#[rstest]
#[case::selected(json!({"bucket_selector": {"buckets_path": {"a": "s"}, "script": "params.a > 1 && params.a < 12"}}), &[1.0, 3.0])]
#[case::selected_by_an_expression(
    json!({"bucket_selector": {"buckets_path": {"a": "s"}, "script": {"source": "a == 4", "lang": "expression"}}}),
    &[1.0]
)]
#[case::sorted_without_gaps(json!({"bucket_sort": {"sort": [{"s": "desc"}]}}), &[4.0, 3.0, 1.0, 0.0])]
#[case::sorted_with_gaps(json!({"bucket_sort": {"sort": ["s"], "gap_policy": "insert_zeros"}}), &[2.0, 0.0, 1.0, 3.0, 4.0])]
#[case::sorted_by_key(json!({"bucket_sort": {"sort": {"_key": {"order": "DESC"}}, "from": 1, "size": 2}}), &[3.0, 2.0])]
#[case::sorted_by_count_then_key(
    json!({"bucket_sort": {"sort": ["_count", {"_key": "desc"}]}}),
    &[2.0, 4.0, 3.0, 1.0, 0.0]
)]
#[case::a_missing_value_last(json!({"bucket_sort": {"sort": ["s", "_key"]}}), &[0.0, 1.0, 3.0, 4.0, 2.0])]
#[case::cut(json!({"bucket_sort": {"from": 1, "size": 3}}), &[1.0, 2.0, 3.0])]
#[case::cut_past_the_end(json!({"bucket_sort": {"from": 5}}), &[])]
fn a_parent_chooses_and_orders_buckets(#[case] x: Value, #[case] expected: &[f64]) {
    assert_eq!(keys(&x, &GAP), expected);
}

/// The result of the sibling `kind` with `options` over the buckets of [`GAP`].
fn beside(kind: &str, options: &Value, sums: &[Option<f64>]) -> Value {
    let mut body = histogram(&json!({}));
    let mut options = options.clone();
    options["buckets_path"] = json!("h>s");
    body["x"] = json!({kind: options});
    ran(&body, buckets(sums)).unwrap()["x"].clone()
}

#[rstest]
#[case::min("min_bucket", json!({}), json!({"value": 1.0, "keys": ["0.0"]}))]
#[case::min_with_gaps("min_bucket", json!({"gap_policy": "insert_zeros"}), json!({"value": 0.0, "keys": ["2.0"]}))]
#[case::max("max_bucket", json!({"format": "0.0"}), json!({"value": 12.0, "value_as_string": "12.0", "keys": ["4.0"]}))]
#[case::avg("avg_bucket", json!({}), json!({"value": 6.75}))]
#[case::sum("sum_bucket", json!({}), json!({"value": 27.0}))]
#[case::stats("stats_bucket", json!({}), json!({"count": 4, "min": 1.0, "max": 12.0, "avg": 6.75, "sum": 27.0}))]
#[case::percentiles(
    "percentiles_bucket",
    json!({"percents": [0, 49, 50, 100]}),
    json!({"values": {"0.0": 1.0, "49.0": 4.0, "50.0": 10.0, "100.0": 12.0}})
)]
#[case::percentiles_as_a_list(
    "percentiles_bucket",
    json!({"percents": [50], "keyed": false, "format": "0"}),
    json!({"values": [{"key": 50.0, "value": 10.0, "50.0_as_string": "10"}]})
)]
fn a_sibling_sums_up_buckets(#[case] kind: &str, #[case] options: Value, #[case] expected: Value) {
    assert_eq!(beside(kind, &options, &GAP), expected);
}

#[test]
fn extended_stats_count_the_deviations_asked_for() {
    let shown = beside(
        "extended_stats_bucket",
        &json!({"sigma": 1, "format": "0.0"}),
        &[Some(2.0), Some(4.0)],
    );
    assert_eq!(shown["sum_of_squares"], json!(20.0));
    assert_eq!(shown["variance_as_string"], json!("1.0"));
    assert_eq!(shown["std_deviation_bounds"]["upper"], json!(4.0));
    assert_eq!(
        shown["std_deviation_bounds_as_string"]["lower"],
        json!("2.0")
    );
}

#[test]
fn siblings_without_values_show_null() {
    let format = json!({"format": "0.0"});
    assert_eq!(
        beside("max_bucket", &format, &[None]),
        json!({"value": null, "keys": []})
    );
    assert_eq!(beside("avg_bucket", &format, &[]), json!({"value": null}));
    assert_eq!(
        beside("stats_bucket", &format, &[]),
        json!({"count": 0, "min": null, "max": null, "avg": null, "sum": 0.0})
    );
    let extended = beside("extended_stats_bucket", &format, &[]);
    assert_eq!(extended["std_deviation"], json!(null));
    assert_eq!(extended.get("std_deviation_as_string"), None);
    assert_eq!(extended.get("std_deviation_bounds_as_string"), None);
}

#[test]
fn equal_buckets_all_give_their_keys() {
    let shown = beside("max_bucket", &json!({}), &[Some(7.0), Some(3.0), Some(7.0)]);
    assert_eq!(shown, json!({"value": 7.0, "keys": ["0.0", "2.0"]}));
}

/// A path to `name` in the only bucket, whose results are these.
#[rstest]
#[case::stat("st.max", 9.0)]
#[case::stat_in_brackets("st[count]", 2.0)]
#[case::own_stat_of_extended_stats("ex.variance", 0.5)]
#[case::bound("ex.std_upper", 3.0)]
#[case::percentile("p.50", 5.0)]
#[case::percentile_as_shown("p[99.9]", 8.0)]
#[case::percentile_of_a_list("l.50", 6.0)]
#[case::distinct("c.value", 4.0)]
#[case::one_bucket("f>s", 11.0)]
#[case::documents_of_one_bucket("f>_count", 13.0)]
#[case::documents_as_a_value("f._count", 13.0)]
#[case::named_bucket("k['b']>s", 21.0)]
#[case::named_bucket_of_filters("q['red']>_count", 31.0)]
#[case::how_many_buckets("k._bucket_count", 2.0)]
#[case::pipeline("x", 11.0)]
#[case::pipeline_with_stats("y.max", 21.0)]
fn a_path_leads_to_a_number(#[case] path: &str, #[case] expected: f64) {
    let shown = paths(path).unwrap();
    assert_eq!(shown["m"]["value"], json!(expected), "{path}");
}

fn paths(path: &str) -> Result<Value, IndexError> {
    let sum = json!({"s": {"sum": {"field": "n"}}});
    let subs = json!({
        "st": {"stats": {"field": "n"}},
        "ex": {"extended_stats": {"field": "n"}},
        "p": {"percentiles": {"field": "n", "percents": [50, 99.9]}},
        "l": {"percentiles": {"field": "n", "percents": [50], "keyed": false}},
        "c": {"cardinality": {"field": "n"}},
        "f": {"filter": {"match_all": {}}, "aggs": sum},
        "k": {"terms": {"field": "k"}, "aggs": sum},
        "q": {"filters": {"filters": {"red": {"match_all": {}}}}},
        "x": {"bucket_script": {"buckets_path": "f>s", "script": "params._value"}},
        "y": {"stats_bucket": {"buckets_path": "k>s"}},
    });
    let body = json!({
        "b": {"terms": {"field": "k"}, "aggs": subs},
        "m": {"max_bucket": {"buckets_path": format!("b>{path}")}},
    });
    let bucket = json!({
        "key": "only", "doc_count": 1,
        "st": {"count": 2, "max": 9.0},
        "ex": {"variance": 0.5, "std_deviation_bounds": {"upper": 3.0}},
        "p": {"values": {"50.0": 5.0, "99.9": 8.0}},
        "l": {"values": [{"key": 50.0, "value": 6.0}]},
        "c": {"value": 4},
        "f": {"doc_count": 13, "s": {"value": 11.0}},
        "k": {"buckets": [
            {"key": "a", "doc_count": 1, "s": {"value": 20.0}}, {"key": "b", "doc_count": 1, "s": {"value": 21.0}},
        ]},
        "q": {"buckets": {"red": {"doc_count": 31}}},
    });
    ran(&body, json!({"b": {"buckets": [bucket]}}))
}

#[rstest]
#[case::several_values(
    "st",
    "but [st] contains multiple values. Please specify which to use."
)]
#[case::percentiles("p", "but [p] contains multiple values. Please specify which to use.")]
#[case::one_bucket("f", "got: [InternalFilter] at aggregation [f]")]
#[case::many_buckets("k", "got: [StringTerms] at aggregation [k]")]
#[case::inside_many_buckets("k>s", "got: [Object[]] at aggregation [k]")]
#[case::text("_key", "got: [String] at aggregation [_key]")]
fn a_path_to_anything_else_fails(#[case] path: &str, #[case] reason: &str) {
    let err = paths(path).unwrap_err();
    assert_eq!(err.kind, ErrorKind::SearchPhaseExecutionException);
    let cause = err.detail.unwrap().caused_by.unwrap();
    assert_eq!(cause.kind, ErrorKind::AggregationExecutionException);
    assert!(cause.reason.ends_with(reason), "{}", cause.reason);
}

#[rstest]
#[case::unknown_stat("st.zz")]
#[case::stat_of_extended_stats("st.variance")]
#[case::bound_of_extended_stats("st.std_upper")]
#[case::percentile_not_asked_for("p.51")]
#[case::stat_of_a_single_value("c.max")]
fn a_value_that_is_not_there_fails(#[case] path: &str) {
    let cause = paths(path).unwrap_err().detail.unwrap().caused_by.unwrap();
    assert_eq!(cause.kind, ErrorKind::IllegalArgumentException, "{path}");
}

/// The order pipelines run in is that of their paths; the other aggregations stay where they are.
#[test]
fn a_pipeline_runs_after_those_it_reads() {
    let script =
        |path: &str| json!({"bucket_script": {"buckets_path": path, "script": "params._value"}});
    let aggs = arranged(&histogram(&json!({
        "a": script("c"), "b": script("a"), "c": script("s"), "d": script("_count"),
    })))
    .unwrap();
    let names: Vec<&str> = aggs[0].subs.iter().map(|agg| agg.name.as_str()).collect();
    assert_eq!(names, ["c", "a", "b", "d", "s"]);
}

#[rstest]
#[case::reads_itself(json!({"b": {"terms": {"field": "k"}, "aggs": {
    "x": {"bucket_script": {"buckets_path": "x", "script": "1"}}}}}),
    "1: Cyclical dependency found with pipeline aggregator [x];")]
#[case::at_every_level(json!({
    "m": {"max_bucket": {"buckets_path": "q"}},
    "b": {"terms": {"field": "k"}, "aggs": {
        "x": {"derivative": {"buckets_path": "_count"}}, "y": {"bucket_sort": {}},
        "c": {"terms": {"field": "k"}, "aggs": {"z": {"cumulative_sum": {"buckets_path": "_count"}}}}}}}),
    "1: No aggregation found for path [q];\
     2: derivative aggregation [x] must have a histogram, date_histogram or auto_date_histogram as parent;\
     3: [y] is configured to perform nothing. Please set either of [sort, size, from] to use bucket_sort;\
     4: cumulative_sum aggregation [z] must have a histogram, date_histogram or auto_date_histogram as parent;")]
#[case::a_pipeline_below_a_pipeline(json!({
    "b": {"terms": {"field": "k"}, "aggs": {"x": {"bucket_script": {"buckets_path": "_count", "script": "1"}}}},
    "m": {"max_bucket": {"buckets_path": "b>x>y"}}}),
    "1: No aggregation [x] found for path [b>x>y];")]
#[case::a_date_histogram_without_gaps(json!({
    "h": {"date_histogram": {"field": "t", "fixed_interval": "1d", "min_doc_count": 1}, "aggs": {
        "x": {"derivative": {"buckets_path": "_count"}}}}}),
    "1: parent histogram of derivative aggregation [x] must have min_doc_count of 0;")]
fn everything_wrong_is_told_at_once(#[case] body: Value, #[case] failures: &str) {
    let err = arranged(&body).unwrap_err();
    assert_eq!(err.kind, ErrorKind::ActionRequestValidationException);
    assert_eq!(err.reason, format!("Validation Failed: {failures}"));
}

#[rstest]
#[case::nothing_before_the_bracket("b>[x]")]
#[case::nothing_in_the_bracket("b[]>s")]
#[case::open_bracket("b['a>s")]
#[case::nothing_before_the_point("b>.max")]
#[case::nothing_after_the_point("b>s.")]
fn a_malformed_path_is_refused(#[case] path: &str) {
    let err = arranged(&json!({"m": {"max_bucket": {"buckets_path": path}}})).unwrap_err();
    assert_eq!(err.kind, ErrorKind::AggregationExecutionException);
    assert!(err.reason.starts_with("Invalid path element ["));
}

/// `composite` keeps the order of its sources, not of their names, when its keys sort.
#[test]
fn composite_keys_sort_by_their_sources() {
    let source = |field: &str| json!({"terms": {"field": field}});
    let body = json!({"c": {
        "composite": {"sources": [{"z": source("z")}, {"a": source("a")}]},
        "aggs": {"x": {"bucket_sort": {"sort": ["_key"]}}},
    }});
    let node = json_tree::parse(&json!({"aggs": body}).to_string()).unwrap();
    let mut aggs = request::parse(&node.fields().unwrap()[0]).unwrap();
    arrange(&mut aggs).unwrap();
    let aggs = crate::aggs::composite::expand(aggs);
    let row = |z: i64, a: i64| json!({"key": {"a": a, "z": z}, "doc_count": 1});
    let mut rendered = json!({"c": {"buckets": [row(2, 1), row(1, 9), row(1, 3)]}});
    let rows = rendered.as_object_mut().unwrap();
    run((&aggs, &[]), rows, &Shelf::default()).unwrap();
    assert_eq!(
        rendered["c"]["buckets"],
        json!([row(1, 3), row(1, 9), row(2, 1)])
    );
}

#[test]
fn a_sibling_inside_one_bucket_and_inside_each_of_many() {
    let inner = json!({
        "k": {"terms": {"field": "k"}}, "m": {"sum_bucket": {"buckets_path": "k>_count"}},
    });
    let body = json!({
        "f": {"filter": {"match_all": {}}, "aggs": inner},
        "r": {"range": {"field": "n", "keyed": true, "ranges": [{"to": 1}]}, "aggs": inner},
    });
    let bucket = |count: u32| {
        json!({"doc_count": count, "k": {"buckets": [
        {"key": "a", "doc_count": count}, {"key": "b", "doc_count": 1}]}})
    };
    let shown = ran(
        &body,
        json!({"f": bucket(5), "r": {"buckets": {"*-1.0": bucket(7)}}}),
    )
    .unwrap();
    assert_eq!(shown["f"]["m"], json!({"value": 6.0}));
    assert_eq!(shown["r"]["buckets"]["*-1.0"]["m"], json!({"value": 8.0}));
}

/// OpenSearch names its Java class, which is not where those of the other aggregations are.
#[test]
fn a_sibling_needs_buckets() {
    let body = json!({"m": {"matrix_stats": {"fields": ["n"]}}, "x": {"max_bucket": {"buckets_path": "m"}}});
    let refused = arranged(&body).unwrap_err();
    let why = "The first aggregation in buckets_path must be a multi-bucket aggregation for aggregation [x] found \
               :org.opensearch.search.aggregations.matrix.stats.MatrixStatsAggregationBuilder for buckets path: m";
    assert!(refused.reason.contains(why), "{}", refused.reason);
}
