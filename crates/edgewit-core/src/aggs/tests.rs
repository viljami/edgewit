use std::sync::Arc;

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::{ErrorKind, IndexError},
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::{Change, Decide},
};

mod buckets;
mod computed;
mod framed;
mod frames;
mod late;
mod listed;
mod many_values;
mod matrices;
mod samples;
mod scripted;
pub(super) mod visits;
mod widths;

const MEMORY: usize = 15 << 20;

/// The aggregation `x` of type `name` with `body`.
pub(super) fn agg(name: &str, body: &Value) -> Result<super::Agg, IndexError> {
    let text = json!({"aggs": {"x": {name: body}}}).to_string();
    let node = json_tree::parse(&text).unwrap();
    let mut aggs = super::parse(node.fields().unwrap().first().unwrap())?;
    Ok(aggs.remove(0))
}

/// What [`agg`] reads `body` as.
pub(super) fn kind_of(name: &str, body: &Value) -> Result<super::request::AggKind, IndexError> {
    agg(name, body).map(|agg| agg.kind)
}

/// The reason of the innermost cause of `refused`.
pub(super) fn cause(refused: Result<super::request::AggKind, IndexError>) -> String {
    root(&refused.unwrap_err()).reason.clone()
}

/// The innermost cause of `error`.
fn root(mut error: &IndexError) -> &IndexError {
    while let Some(cause) = error
        .detail
        .as_ref()
        .and_then(|detail| detail.caused_by.as_ref().or(detail.cause.as_ref()))
    {
        error = cause;
    }
    error
}

/// An engine with indices `a` and `b`, each holding numbered documents with a keyword and a number.
struct Indices {
    _dir: TempDir,
    engine: Engine,
}

impl Indices {
    fn aggregate(&self, expr: &str, aggs: &Value) -> Result<Value, IndexError> {
        self.aggregate_of(expr, &json!({"match_all": {}}), aggs)
    }

    /// The same over what `query` matches.
    fn aggregate_of(&self, expr: &str, query: &Value, aggs: &Value) -> Result<Value, IndexError> {
        let body = json!({"size": 0, "query": query, "aggs": aggs}).to_string();
        let node = json_tree::parse(&body).unwrap();
        let request = request::search(Some(&node), None, None)?;
        let result = search::search(&self.engine.targets(expr).unwrap(), &request)?;
        Ok(Value::Object(result.aggregations.unwrap()))
    }
}

#[fixture]
fn indices() -> Indices {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        MEMORY,
    );
    engine.recover().unwrap();
    for (name, docs) in [
        (
            "a",
            vec![
                json!({"k": "x", "n": 1}),
                json!({"k": "y", "n": 2}),
                json!({"k": "x", "n": 4}),
            ],
        ),
        ("b", vec![json!({"k": "x", "n": 10}), json!({"k": "z"})]),
    ] {
        let mut meta = IndexMeta::new(name).unwrap();
        meta.mappings = Mappings::parse(&json!({
            "properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}
        }))
        .unwrap();
        engine.catalog().create(meta).unwrap();
        let (_, shard) = engine.index_for(name, "0").unwrap();
        for (id, doc) in docs.iter().enumerate() {
            let source = doc.to_string();
            shard
                .write(&id.to_string(), |_| Ok(Change::Index(source)))
                .unwrap();
        }
        engine.refresh(name).unwrap();
    }
    Indices { _dir: dir, engine }
}

#[rstest]
fn metrics_reduce_across_indices(indices: Indices) {
    let got = indices
        .aggregate(
            "a,b",
            &json!({"s": {"stats": {"field": "n"}}, "c": {"cardinality": {"field": "k"}}}),
        )
        .unwrap();
    assert_eq!(
        got,
        json!({
            "s": {"count": 4, "min": 1.0, "max": 10.0, "avg": 4.25, "sum": 17.0},
            "c": {"value": 3}
        })
    );
}

/// Values of one bucket from two shards.
#[rstest]
fn histograms_reduce_across_indices(indices: Indices) {
    let asked = json!({"p": {"percentiles": {"field": "n", "percents": [50, 75, 100], "hdr": {}}}});
    let got = indices.aggregate("a,b", &asked).unwrap();
    let whole = |percent: &str| got["p"]["values"][percent].as_f64().unwrap().floor();
    assert_eq!(
        json!(["50.0", "75.0", "100.0"].map(whole)),
        json!([2.0, 4.0, 10.0])
    );
}

#[rstest]
fn terms_count_documents_and_nest_metrics(indices: Indices) {
    let got = indices
        .aggregate(
            "a,b",
            &json!({"k": {"terms": {"field": "k"}, "aggs": {"m": {"max": {"field": "n"}}}}}),
        )
        .unwrap();
    let buckets = &got["k"]["buckets"];
    assert_eq!(
        buckets[0],
        json!({"key": "x", "doc_count": 3, "m": {"value": 10.0}})
    );
    assert_eq!(
        buckets[2],
        json!({"key": "z", "doc_count": 1, "m": {"value": null}})
    );
}

#[rstest]
fn histograms_fill_empty_buckets(indices: Indices) {
    let got = indices
        .aggregate(
            "a",
            &json!({"h": {"histogram": {"field": "n", "interval": 1}}}),
        )
        .unwrap();
    let counts: Vec<&Value> = got["h"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| &bucket["doc_count"])
        .collect();
    assert_eq!(counts, [1, 1, 0, 1]);
}

/// Empty buckets come from the request, not the data, so they are capped at `search.max_buckets` (65535) instead of
/// growing until the node runs out of memory.
#[rstest]
#[case::wide_bounds(json!({"histogram": {"field": "n", "interval": 1, "min_doc_count": 0, "extended_bounds": {"min": 0, "max": 1e12}}}))]
#[case::key_stops_growing(json!({"histogram": {"field": "n", "interval": 1, "min_doc_count": 0, "extended_bounds": {"min": 1e17, "max": 1.000_000_000_000_000_1e17}}}))]
#[case::date_millis(json!({"date_histogram": {"field": "n", "fixed_interval": "1ms", "min_doc_count": 0, "extended_bounds": {"min": 0, "max": 4_102_444_800_000_i64}}}))]
fn empty_buckets_past_max_buckets_are_refused(indices: Indices, #[case] agg: Value) {
    let error = indices.aggregate("a", &json!({"h": agg})).unwrap_err();
    assert_eq!(error.kind, ErrorKind::SearchPhaseExecutionException);
    assert!(
        error.failure().contains("[65535] but was [65536]"),
        "{}",
        error.failure()
    );
}

#[rstest]
fn empty_buckets_up_to_max_buckets_are_filled(indices: Indices) {
    let agg = json!({"histogram": {"field": "n", "interval": 1, "min_doc_count": 0, "extended_bounds": {"min": 0, "max": 65_534}}});
    let got = indices.aggregate("a", &json!({"h": agg})).unwrap();
    assert_eq!(got["h"]["buckets"].as_array().unwrap().len(), 65_535);
}

#[rstest]
fn a_keyword_cannot_be_averaged(indices: Indices) {
    let error = indices
        .aggregate("a", &json!({"m": {"avg": {"field": "k"}}}))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::SearchPhaseExecutionException);
}

/// Several blocks of documents whose `n` rises with the doc id, every third one `x`, and every seventh deleted: the
/// aggregations see a filtered, sparse set, so blocks of matches straddle the column's spans and some spans fall
/// wholly in one bucket. Counts and sums must be those of the documents themselves.
#[test]
fn filtered_histograms_over_many_blocks_count_each_live_match_once() {
    let (_dir, engine) = many(COUNT);
    let count = COUNT;

    let body = json!({
        "size": 0,
        "query": {"term": {"k": "x"}},
        "aggs": {
            "h": {"histogram": {"field": "n", "interval": 1000}, "aggs": {"s": {"sum": {"field": "n"}}}},
            "t": {"terms": {"field": "k"}}
        }
    });
    let (_, got) = search_many(&engine, &body);

    let live: Vec<i64> = (0..count).filter(|n| n % 3 == 0 && n % 7 != 0).collect();
    let buckets: Vec<Value> = (0..5)
        .map(|bucket| {
            let inside: Vec<i64> = live
                .iter()
                .copied()
                .filter(|n| n / 1000 == bucket)
                .collect();
            let sum: i64 = inside.iter().sum();
            let float = |n: i64| f64::from(i32::try_from(n).unwrap());
            json!({"key": float(bucket * 1000), "doc_count": inside.len(), "s": {"value": float(sum)}})
        })
        .collect();
    assert_eq!(got["h"]["buckets"], Value::Array(buckets));
    assert_eq!(
        got["t"]["buckets"],
        json!([{"key": "x", "doc_count": live.len()}])
    );
}

/// Without a query, every live document is aggregated block by block without running one: the counts must still
/// leave out the deleted documents, on the counting paths of `terms` and of `histogram` alike.
#[test]
fn match_all_aggregations_count_each_live_document_once() {
    let (_dir, engine) = many(COUNT);
    let body = json!({
        "size": 0,
        "aggs": {
            "h": {"histogram": {"field": "n", "interval": 1000}},
            "t": {"terms": {"field": "m"}}
        }
    });
    let (total, got) = search_many(&engine, &body);

    let live: Vec<i64> = (0..COUNT).filter(|n| n % 7 != 0).collect();
    assert_eq!(total, Some((u64::try_from(live.len()).unwrap(), true)));
    let in_bucket = |bucket: i64| live.iter().filter(|n| *n / 1000 == bucket).count();
    let float = |n: i64| f64::from(i32::try_from(n).unwrap());
    let histogram: Vec<Value> = (0..5)
        .map(|bucket| json!({"key": float(bucket * 1000), "doc_count": in_bucket(bucket)}))
        .collect();
    assert_eq!(got["h"]["buckets"], Value::Array(histogram));
    let mut terms: Vec<(usize, i64)> = (0..5)
        .map(|m| (live.iter().filter(|n| *n % 5 == m).count(), m))
        .collect();
    terms.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let terms: Vec<Value> = terms
        .into_iter()
        .map(|(doc_count, key)| json!({"key": key, "doc_count": doc_count}))
        .collect();
    assert_eq!(got["t"]["buckets"], Value::Array(terms));
}

/// Documents in index `many`, each with a keyword `k`, its number `n` and `m`, `n` modulo 5. Written in one
/// batch, so they span several blocks of one segment, and every seventh deleted after.
pub(super) const COUNT: i64 = 5000;

pub(super) fn many(count: i64) -> (TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        MEMORY,
    );
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("many").unwrap();
    meta.mappings = Mappings::parse(&json!({
        "properties": {"k": {"type": "keyword"}, "n": {"type": "long"}, "m": {"type": "long"}}
    }))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("many", "0").unwrap();
    let ops: Vec<(String, crate::shard::Decide<'_>)> = (0..count)
        .map(|n| {
            let k = if n % 3 == 0 { "x" } else { "y" };
            let source = json!({"k": k, "n": n, "m": n % 5}).to_string();
            let decide: crate::shard::Decide<'_> = Box::new(move |_| Ok(Change::Index(source)));
            (n.to_string(), decide)
        })
        .collect();
    assert!(shard.write_batch(ops).iter().all(Result::is_ok));
    let deletes: Vec<(String, crate::shard::Decide<'_>)> = (0..count)
        .filter(|n| n % 7 == 0)
        .map(|n| {
            let decide: crate::shard::Decide<'_> = Box::new(|_| Ok(Change::Delete));
            (n.to_string(), decide)
        })
        .collect();
    assert!(shard.write_batch(deletes).iter().all(Result::is_ok));
    engine.refresh("many").unwrap();
    (dir, engine)
}

/// The total and the aggregations of searching index `many` with `body`.
pub(super) fn search_many(engine: &Engine, body: &Value) -> (Option<(u64, bool)>, Value) {
    let node = json_tree::parse(&body.to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let result = search::search(&engine.targets("many").unwrap(), &request).unwrap();
    (result.total, Value::Object(result.aggregations.unwrap()))
}

/// Past 65,536 values a keyword's documents are counted another way than below it, alone and with a metric.
#[test]
fn terms_on_a_field_of_many_values_count_each_document_once() {
    let (_dir, engine) = many(0);
    let (_, shard) = engine.index_for("many", "0").unwrap();
    let values = 65_536 + 10;
    let docs = (0..values + 2).map(|n| {
        let k = if n < values { n } else { 7 };
        let source = json!({"k": format!("{k:06}"), "n": n}).to_string();
        let change: Decide<'_> = Box::new(move |_| Ok(Change::Index(source)));
        (n.to_string(), change)
    });
    for written in shard.write_batch(docs.collect()) {
        written.unwrap();
    }
    engine.refresh("many").unwrap();
    let sum = json!({"n": {"sum": {"field": "n"}}});
    let body = json!({"size": 0, "aggs": {
        "alone": {"terms": {"field": "k", "size": 2}},
        "summed": {"terms": {"field": "k", "size": 1, "order": {"n": "asc"}}, "aggs": sum},
        "common": {"terms": {"field": "k", "size": 1}, "aggs": sum},
    }});

    let (_, aggs) = search_many(&engine, &body);

    assert_eq!(
        aggs["alone"]["buckets"],
        json!([{"key": "000007", "doc_count": 3}, {"key": "000000", "doc_count": 1}])
    );
    assert_eq!(aggs["alone"]["sum_other_doc_count"], values - 2);
    let first = json!([{"key": "000000", "doc_count": 1, "n": {"value": 0.0}}]);
    assert_eq!(aggs["summed"]["buckets"], first);
    let total = f64::from(7 + values + values + 1);
    let common = json!([{"key": "000007", "doc_count": 3, "n": {"value": total}}]);
    assert_eq!(aggs["common"]["buckets"], common);
}

/// `filter`, `filters` and `missing` see the search's matches block by block, `global` every live document, each once.
#[test]
fn queries_make_buckets_over_many_blocks() {
    let (_dir, engine) = many(COUNT);
    let third = json!({"term": {"k": "x"}});
    let sum = json!({"s": {"sum": {"field": "n"}}});
    let body = json!({
        "size": 0,
        "query": {"range": {"n": {"gte": 1500}}},
        "aggs": {
            "f": {"filter": third, "aggs": sum},
            "fs": {"filters": {"filters": [third, {"range": {"n": {"lt": 2000}}}], "other_bucket": true}},
            "in": {"terms": {"field": "m", "size": 1}, "aggs": {"f": {"filter": third}}},
            "g": {"global": {}, "aggs": {"f": {"filter": third, "aggs": sum}}},
            "without": {"missing": {"field": "k"}},
            "without_any": {"missing": {"field": "zz"}}
        }
    });
    let (_, got) = search_many(&engine, &body);

    let live = |test: &dyn Fn(i64) -> bool| -> Vec<i64> {
        (0..COUNT).filter(|n| n % 7 != 0 && test(*n)).collect()
    };
    let total = |found: &[i64]| f64::from(i32::try_from(found.iter().sum::<i64>()).unwrap());
    let thirds = live(&|n| n >= 1500 && n % 3 == 0);
    let expected = json!({"doc_count": thirds.len(), "s": {"value": total(&thirds)}});
    assert_eq!(got["f"], expected);
    let early = live(&|n| (1500..2000).contains(&n)).len();
    let rest = live(&|n| n >= 2000 && n % 3 != 0).len();
    let filters = json!([{"doc_count": thirds.len()}, {"doc_count": early}, {"doc_count": rest}]);
    assert_eq!(got["fs"]["buckets"], filters);
    let bucket = &got["in"]["buckets"][0];
    let m = bucket["key"].as_i64().unwrap();
    let inside = live(&|n| n >= 1500 && n % 3 == 0 && n % 5 == m).len();
    assert_eq!(bucket["f"]["doc_count"], inside);
    let every = live(&|_| true).len();
    let all_thirds = live(&|n| n % 3 == 0);
    let global = json!({"doc_count": every, "f": {"doc_count": all_thirds.len(), "s": {"value": total(&all_thirds)}}});
    assert_eq!(got["g"], global);
    assert_eq!(got["without"]["doc_count"], 0);
    assert_eq!(got["without_any"]["doc_count"], live(&|n| n >= 1500).len());
}

/// `min_doc_count: 0` shows the values no match has, unless `size` buckets that have some come first.
#[rstest]
#[case::all(json!({"field": "k"}), json!([["x", 1], ["y", 0]]))]
#[case::included(json!({"field": "k", "include": ["y"]}), json!([["y", 0]]))]
#[case::numbers(json!({"field": "n"}), json!([[4, 1], [1, 0], [2, 0]]))]
#[case::full(json!({"field": "k", "size": 1}), json!([["x", 1]]))]
#[case::fewest_first(json!({"field": "k", "size": 1, "order": {"_count": "asc"}}), json!([["y", 0]]))]
#[case::unmapped(json!({"field": "zz"}), json!([]))]
fn terms_without_documents_show(
    indices: Indices,
    #[case] mut terms: Value,
    #[case] expected: Value,
) {
    terms["min_doc_count"] = json!(0);
    let four = json!({"term": {"n": 4}});
    for (path, aggs) in [
        ("/t", json!({"t": {"terms": terms}})),
        (
            "/f/t",
            json!({"f": {"filter": {"match_all": {}}, "aggs": {"t": {"terms": terms}}}}),
        ),
    ] {
        let body = json!({"size": 0, "query": four, "aggs": aggs}).to_string();
        let request = request::search(Some(&json_tree::parse(&body).unwrap()), None, None).unwrap();
        let found = search::search(&indices.engine.targets("a").unwrap(), &request).unwrap();
        let found = Value::Object(found.aggregations.unwrap());
        let buckets = found.pointer(path).unwrap()["buckets"].as_array().unwrap();
        let shown: Vec<Value> = buckets
            .iter()
            .map(|b| json!([b["key"], b["doc_count"]]))
            .collect();
        assert_eq!(Value::Array(shown), expected);
    }
}

/// Dates show, and the bounds of ranges are read, in the locale of the field, also in a format of the aggregation.
#[rstest]
#[case::own(json!({"max": {"field": "d"}}), "/value_as_string", "15 août 2024")]
#[case::given(json!({"max": {"field": "d", "format": "EEEE"}}), "/value_as_string", "jeudi")]
#[case::range(
    json!({"date_range": {"field": "d", "ranges": [{"from": "3 février 2024"}]}}),
    "/buckets/0/key",
    "3 février 2024-*"
)]
#[case::range_in_a_format(
    json!({"date_range": {"field": "d", "format": "MMMM yyyy", "ranges": [{"from": "août 2024"}]}}),
    "/buckets/0/key",
    "août 2024-*"
)]
fn dates_are_in_the_locale_of_their_field(
    indices: Indices,
    #[case] agg: Value,
    #[case] at: &str,
    #[case] shown: &str,
) {
    let engine = &indices.engine;
    let mut meta = IndexMeta::new("dates").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "d": {"type": "date", "format": "d MMMM yyyy", "locale": "fr"}
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("dates", "0").unwrap();
    let source = json!({"d": "15 août 2024"}).to_string();
    shard.write("0", |_| Ok(Change::Index(source))).unwrap();
    engine.refresh("dates").unwrap();

    let answer = indices.aggregate("dates", &json!({ "a": agg })).unwrap();
    assert_eq!(answer["a"].pointer(at), Some(&json!(shown)), "{answer}");
}
