//! Histograms with `hard_bounds`, `order` and `offset` over an index (ADR 0225).

use super::{COUNT, Indices, buckets::index_of, indices, json, many, rstest, search_many};
use crate::{
    catalog::IndexMeta,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::Change,
};
use serde_json::Value;

/// The keys of `buckets` and their counts.
fn rows(shown: &Value) -> Vec<(f64, u64)> {
    let buckets = shown["buckets"].as_array().unwrap().iter();
    let row = |bucket: &Value| {
        (
            bucket["key"].as_f64().unwrap(),
            bucket["doc_count"].as_u64().unwrap(),
        )
    };
    buckets.map(row).collect()
}

/// Every way that a block of documents is counted leaves out the buckets beyond the bounds.
#[test]
fn hard_bounds_hold_over_many_blocks() {
    let (_dir, engine) = many(COUNT);
    let live = |low: i64, high: i64| (low..high).filter(|n| n % 7 != 0).count();
    let hard = json!({"min": 1200, "max": 2900});
    let sum = json!({"s": {"sum": {"field": "m"}}});
    let numbers = json!({"field": "n", "interval": 1000, "hard_bounds": hard});
    let dates = json!({"field": "n", "fixed_interval": "1000ms", "hard_bounds": hard});
    let body = json!({"size": 0, "aggs": {
        "numbers": {"histogram": numbers},
        "numbers_with_sums": {"histogram": numbers, "aggs": sum},
        "dates": {"date_histogram": dates},
        "dates_with_sums": {"date_histogram": dates, "aggs": sum},
        "of_dates": {"date_histogram": {"field": "n", "fixed_interval": "1000ms", "offset": -1, "min_doc_count": 1}},
    }});
    let (_, got) = search_many(&engine, &body);
    let count = |low, high| u64::try_from(live(low, high)).unwrap();
    for name in ["numbers", "numbers_with_sums"] {
        assert_eq!(rows(&got[name]), [(2000.0, count(2000, 3000))], "{name}");
    }
    // The bounds of dates are starts of intervals, and the last is left out.
    for name in ["dates", "dates_with_sums"] {
        assert_eq!(rows(&got[name]), [(1000.0, count(1000, 2000))], "{name}");
    }
    let mut moved = vec![(-1.0, count(0, 999))];
    moved.extend(
        [999, 1999, 2999, 3999]
            .map(|key| (f64::from(key), count(key.into(), i64::from(key) + 1000))),
    );
    moved.push((4999.0, count(4999, 5000)));
    assert_eq!(rows(&got["of_dates"]), moved);
}

#[rstest]
#[case::most_first(json!({"_count": "desc"}), &[(0.0, 2), (4.0, 1), (2.0, 0)])]
#[case::last_first(json!({"_key": "desc"}), &[(4.0, 1), (2.0, 0), (0.0, 2)])]
#[case::least_maximum(json!({"most": "asc"}), &[(2.0, 0), (0.0, 2), (4.0, 1)])]
#[case::greatest_minimum(json!({"least": "desc"}), &[(2.0, 0), (4.0, 1), (0.0, 2)])]
#[case::no_deviation_last(json!({"all.std_deviation": "asc"}), &[(4.0, 1), (0.0, 2), (2.0, 0)])]
#[case::least_squares(json!({"all.sum_of_squares": "asc"}), &[(2.0, 0), (0.0, 2), (4.0, 1)])]
fn buckets_show_in_order(#[case] order: Value, #[case] expected: &[(f64, u64)]) {
    let index = index_of([json!({"n": 0}), json!({"n": 1}), json!({"n": 4})]);
    let asked = json!({
        "histogram": {"field": "n", "interval": 2, "order": order},
        "aggs": {
            "most": {"max": {"field": "n"}}, "least": {"min": {"field": "n"}},
            "all": {"extended_stats": {"field": "n"}},
        },
    });
    let shown = index.aggregate("visits", &json!({ "x": asked })).unwrap();
    assert_eq!(rows(&shown["x"]), expected);
}

/// The first index lacks the field, so the second decides how the values of a `terms` show.
#[test]
fn terms_show_as_in_the_index_that_has_them() {
    let index = index_of([json!({"tag": "x", "ok": true})]);
    let mut meta = IndexMeta::new("before").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {"tag": {"type": "keyword"}}})).unwrap();
    index.engine.catalog().create(meta).unwrap();
    let (_, shard) = index.engine.index_for("before", "0").unwrap();
    shard
        .write("0", |_| Ok(Change::Index(json!({"tag": "x"}).to_string())))
        .unwrap();
    index.engine.refresh("before").unwrap();
    let ok = json!({"terms": {"field": "ok"}});
    let asked = json!({"ok": ok, "tag": {"terms": {"field": "tag"}, "aggs": {"ok": ok}}});
    let shown = index.aggregate("before,visits", &asked).unwrap();
    let expected = json!([{"key": 1, "key_as_string": "true", "doc_count": 1}]);
    assert_eq!(shown["ok"]["buckets"], expected);
    assert_eq!(shown["tag"]["buckets"][0]["ok"]["buckets"], expected);
    assert_eq!(shown["tag"]["buckets"][0]["doc_count"], 2);
}

/// An empty bucket has no hits, though `hard_bounds` left out a value that lies in it.
#[test]
fn an_empty_bucket_has_no_hits() {
    let index = index_of([json!({"when": 5}), json!({"when": 25})]);
    let asked = json!({"x": {
        "date_histogram": {
            "field": "when", "fixed_interval": "10ms", "offset": 2,
            "hard_bounds": {"max": 20}, "extended_bounds": {"max": 20},
        },
        "aggs": {"hits": {"top_hits": {}}},
    }});
    let shown = index.aggregate("visits", &asked).unwrap();
    let hits = shown["x"]["buckets"].as_array().unwrap().iter();
    let hits: Vec<_> = hits
        .map(|bucket| {
            (
                bucket["key"].as_i64().unwrap(),
                bucket["hits"]["hits"]["total"]["value"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(hits, [(2, 1), (12, 0), (22, 0)]);
}

#[rstest]
fn the_profile_names_what_collects(indices: Indices) {
    let mut meta = IndexMeta::new("ranged").unwrap();
    let mapping = json!({"properties": {"r": {"type": "date_range"}, "i": {"type": "integer_range"}, "n": {"type": "long"}}});
    meta.mappings = Mappings::parse(&mapping).unwrap();
    indices.engine.catalog().create(meta).unwrap();
    let body = json!({"size": 0, "profile": true, "aggs": {
        "a": {"histogram": {"field": "i", "interval": 1}},
        "b": {"date_histogram": {"field": "r", "calendar_interval": "day"}},
        "c": {"histogram": {"field": "n", "interval": 1}},
        "d": {"matrix_stats": {"fields": ["n"]}},
    }});
    let node = json_tree::parse(&body.to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let found = search::search(&indices.engine.targets("ranged").unwrap(), &request).unwrap();
    let profile = found.profile.unwrap();
    let aggs = profile[0]["aggregations"].as_array().unwrap().iter();
    let names: Vec<&str> = aggs.map(|agg| agg["type"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "RangeHistogramAggregator",
            "DateRangeHistogramAggregator",
            "NumericHistogramAggregator",
            "MatrixStatsAggregator"
        ]
    );
}

/// The first ranges of a segment are read each from its text, and all of them at once after that.
#[test]
fn many_ranges_count_as_few_do() {
    let mut meta = IndexMeta::new("ranged").unwrap();
    let kinds = ["long_range", "double_range", "date_range"];
    let fields = kinds.map(|kind| (kind.to_owned(), json!({ "type": kind })));
    let mut fields: serde_json::Map<String, Value> = fields.into_iter().collect();
    fields["date_range"]["format"] = json!("epoch_millis");
    meta.mappings = Mappings::parse(&json!({ "properties": fields })).unwrap();
    let index = index_of([]);
    index.engine.catalog().create(meta).unwrap();
    let (_, shard) = index.engine.index_for("ranged", "0").unwrap();
    // Document n has a range that starts below zero for some, and every third one a second range.
    let ranges_of = |n: i64| {
        let one = [n * 3 - 200, n * 3 - 200 + n % 25];
        if n % 3 == 0 {
            vec![one, [n + 900, n + 905]]
        } else {
            vec![one]
        }
    };
    for n in 0..300 {
        let ranges: Vec<Value> = ranges_of(n)
            .iter()
            .map(|[low, high]| json!({"gte": low, "lte": high}))
            .collect();
        let source =
            json!({"long_range": ranges, "double_range": ranges, "date_range": ranges}).to_string();
        shard
            .write(&n.to_string(), |_| Ok(Change::Index(source)))
            .unwrap();
    }
    index.engine.refresh("ranged").unwrap();
    let mut expected = std::collections::BTreeMap::new();
    for n in 0..300 {
        let ranges = ranges_of(n).into_iter();
        let reached = ranges.flat_map(|[low, high]| low.div_euclid(10)..=high.div_euclid(10));
        for index in reached.collect::<std::collections::BTreeSet<_>>() {
            *expected.entry(index * 10).or_insert(0) += 1;
        }
    }
    let expected: Vec<(f64, u64)> = expected
        .into_iter()
        .map(|(key, count)| (super::super::values::to_f64(key), count))
        .collect();
    let numbers =
        |field: &str| json!({"histogram": {"field": field, "interval": 10, "min_doc_count": 1}});
    let dates = json!({"date_histogram": {"field": "date_range", "fixed_interval": "10ms", "min_doc_count": 1}});
    let asked =
        json!({"long": numbers("long_range"), "double": numbers("double_range"), "date": dates});
    let shown = index.aggregate("ranged", &asked).unwrap();
    for name in ["long", "double", "date"] {
        assert_eq!(rows(&shown[name]), expected, "{name}");
    }
}
