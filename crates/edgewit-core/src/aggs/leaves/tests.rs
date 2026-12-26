use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::Change,
};

struct Visits {
    _dir: TempDir,
    engine: Engine,
}

/// Three indices of one shard each: `one` has a segment, `many` has four, and `other` has other values.
fn visits() -> Visits {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    for (name, refreshes, first) in [("one", 1000, 0), ("many", 50, 0), ("other", 1000, 150)] {
        let mut meta = IndexMeta::new(name).unwrap();
        let properties = json!({
            "k": {"type": "keyword"}, "g": {"type": "keyword"}, "tags": {"type": "keyword"}, "n": {"type": "long"},
            "ns": {"type": "long"}, "x": {"type": "double"}, "ok": {"type": "boolean"}, "far": {"type": "long"},
            "when": {"type": "date"},
        });
        meta.mappings = Mappings::parse(&json!({"properties": properties})).unwrap();
        engine.catalog().create(meta).unwrap();
        let (_, shard) = engine.index_for(name, "0").unwrap();
        for id in first..first + 200_i64 {
            let mut doc = json!({
                "k": format!("k{}", id * 7 % 31), "g": format!("g{}", id % 3), "n": id * 5 % 23 - 4,
                "tags": [format!("t{}", id % 5), format!("t{}", id % 7), format!("t{}", id % 5)],
                "ns": [id % 4, id % 6], "x": 0.5 * f64::from(i32::try_from(id % 9).unwrap()), "ok": id % 4 == 0,
                "far": id % 11 * 1_000_000_007, "when": format!("2026-01-{:02}", id % 28 + 1),
            });
            if id % 10 == 0 {
                let fields = doc.as_object_mut().unwrap();
                fields.remove("k");
                fields.remove("n");
            }
            let source = doc.to_string();
            let write = |_: Option<&_>| Ok(Change::Index(source));
            shard.write(&id.to_string(), write).unwrap();
            if (id + 1) % refreshes == 0 {
                engine.refresh(name).unwrap();
            }
        }
        engine.refresh(name).unwrap();
    }
    Visits { _dir: dir, engine }
}

impl Visits {
    fn aggregate(&self, expr: &str, aggs: &Value) -> Value {
        let body = json!({"size": 0, "query": {"range": {"far": {"gte": 0}}}, "aggs": aggs});
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        let result = search::search(&self.engine.targets(expr).unwrap(), &request).unwrap();
        Value::Object(result.aggregations.unwrap())
    }
}

/// `value` without the objects named `spare`.
fn without_spare(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.remove("spare");
            fields.values_mut().for_each(without_spare);
        }
        Value::Array(items) => items.iter_mut().for_each(without_spare),
        _ => {}
    }
}

/// A `terms` with something inside it makes a bucket for each value at once: one with nothing inside gives the same.
#[rstest]
#[case::keywords(json!({"field": "k"}))]
#[case::every_keyword(json!({"field": "k", "size": 100}))]
#[case::as_many_as_there_are(json!({"field": "tags", "size": 7}))]
#[case::one_less(json!({"field": "tags", "size": 6}))]
#[case::numbers(json!({"field": "n", "size": 5}))]
#[case::booleans(json!({"field": "ok"}))]
#[case::dates(json!({"field": "when", "size": 4}))]
#[case::doubles(json!({"field": "x", "size": 4}))]
#[case::several_numbers(json!({"field": "ns", "size": 3}))]
#[case::numbers_far_apart(json!({"field": "far", "size": 3}))]
#[case::by_key(json!({"field": "k", "size": 4, "order": {"_key": "asc"}}))]
#[case::by_key_backwards(json!({"field": "n", "size": 4, "order": {"_key": "desc"}}))]
#[case::the_rarest(json!({"field": "k", "size": 4, "order": {"_count": "asc"}}))]
#[case::by_count_and_key(json!({"field": "k", "size": 4, "order": [{"_count": "desc"}, {"_key": "desc"}]}))]
#[case::two_at_least(json!({"field": "k", "min_doc_count": 3, "size": 2}))]
#[case::empty_ones_too(json!({"field": "k", "min_doc_count": 0, "size": 100}))]
#[case::a_few_with_empty_ones(json!({"field": "k", "min_doc_count": 0, "size": 4}))]
#[case::the_rarest_with_empty_ones(json!({"field": "k", "min_doc_count": 0, "size": 4, "order": {"_count": "asc"}}))]
#[case::with_a_missing_value(json!({"field": "k", "missing": "none", "size": 4}))]
#[case::some_keywords(json!({"field": "k", "include": "k1.*", "size": 3}))]
#[case::no_values(json!({"field": "nowhere"}))]
fn the_buckets_are_those_of_a_terms_with_something_inside(#[case] body: Value) {
    let visits = visits();
    let inside = [
        json!({"terms": {"field": "g"}}),
        json!({"terms": {"field": "k", "size": 3, "order": {"_key": "asc"}}}),
        json!({"histogram": {"field": "n", "interval": 5}}),
        json!({"auto_date_histogram": {"field": "when", "buckets": 3}}),
        json!({"variable_width_histogram": {"field": "x", "buckets": 2}}),
        json!({"variable_width_histogram": {"field": "n", "buckets": 2, "shard_size": 3, "initial_buffer": 5}}),
        json!({"filter": {"range": {"n": {"gte": 3}}}}),
        json!({"sampler": {"shard_size": 40}}),
        json!({"global": {}}),
        json!({"missing": {"field": "k"}}),
        json!({"composite": {"sources": [{"g": {"terms": {"field": "g"}}}]}}),
    ];
    for outer in inside {
        for expr in ["one", "many", "one,other", "many,other", "many,one"] {
            let leaf = |spare: Value| {
                let mut outer = outer.clone();
                let mut inner = json!({"terms": body});
                inner["aggs"] = spare;
                outer["aggs"] = json!({"y": inner});
                let mut shown = visits.aggregate(expr, &json!({"x": outer}));
                without_spare(&mut shown);
                shown
            };

            let found = leaf(json!({}));

            let expected = leaf(json!({"spare": {"value_count": {"field": "g"}}}));
            assert_eq!(found, expected, "{outer} on {expr}");
        }
    }
}

/// Several inside one bucket, with and without something inside or several values, are each counted for themselves.
#[rstest]
#[case::two_that_only_count(json!({"a": {"terms": {"field": "k", "size": 4}}, "b": {"terms": {"field": "n", "size": 4}}}))]
#[case::beside_a_metric(json!({"a": {"terms": {"field": "k", "size": 4}}, "b": {"sum": {"field": "x"}}}))]
#[case::beside_several_values(json!({"a": {"terms": {"field": "tags", "size": 4}}, "b": {"terms": {"field": "k"}}}))]
#[case::three_deep(json!({"a": {"terms": {"field": "g"}, "aggs": {"c": {"terms": {"field": "k", "size": 2}}}}}))]
fn siblings_count_for_themselves(#[case] inside: Value) {
    let visits = visits();
    // One with something inside keeps every one beside it from only counting; `spare` does it for the innermost.
    let mut apart = inside.clone();
    for agg in apart.as_object_mut().unwrap().values_mut() {
        let innermost = if agg["aggs"].is_null() {
            agg
        } else {
            &mut agg["aggs"]["c"]
        };
        if innermost["terms"].is_object() {
            innermost["aggs"] = json!({"spare": {"value_count": {"field": "g"}}});
        }
    }
    for expr in ["one", "many", "many,other"] {
        let shown = |inside: &Value| {
            let outer = json!({"x": {"terms": {"field": "n", "size": 30}, "aggs": inside}});
            let mut shown = visits.aggregate(expr, &outer);
            without_spare(&mut shown);
            shown
        };

        assert_eq!(shown(&inside), shown(&apart), "{expr}");
    }
}

/// Counting does not change what an aggregation that reads the buckets afterwards is given.
#[test]
fn a_pipeline_reads_the_buckets_that_are_shown() {
    let aggs = |inner: Value| {
        json!({"x": {"terms": {"field": "g"}, "aggs": {
            "y": inner,
            "most": {"max_bucket": {"buckets_path": "y>_count"}},
            "number": {"bucket_script": {"buckets_path": {"n": "y._bucket_count"}, "script": "params.n"}},
        }}})
    };
    let visits = visits();

    let found = visits.aggregate("many", &aggs(json!({"terms": {"field": "k", "size": 3}})));

    let mut expected = json!({"terms": {"field": "k", "size": 3}});
    expected["aggs"] = json!({"spare": {"value_count": {"field": "g"}}});
    let mut expected = visits.aggregate("many", &aggs(expected));
    without_spare(&mut expected);
    assert_eq!(found, expected);
    assert_eq!(found["x"]["buckets"][0]["number"]["value"], 3.0);
}
