//! What a search counts for each kind of aggregation (ADR 0174), found as the least limit it runs with. The limit is the
//! process's, so this file holds one test and runs alone.

use std::sync::Arc;

use edgewit_core::{
    breaker::{kinds::FIELDDATA, set_limit, stats},
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    search::{self, repeated, request},
    shard::{Change, Decide},
};
use serde_json::{Value, json};

const DOCUMENTS: usize = 300;

/// An index whose documents have values of their own in every field.
fn engine(dir: &std::path::Path) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "point": {"type": "geo_point"},
        "o": {"type": "nested", "properties": {"v": {"type": "keyword"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("a", "0").unwrap();
    let docs = (0..DOCUMENTS).map(|n| {
        let source = json!({"k": format!("k{n:03}"), "n": n, "point": [n % 180, n % 90], "o": [{"v": format!("v{n:03}")}]});
        let change: Decide<'_> = Box::new(move |_| Ok(Change::Index(source.to_string())));
        (n.to_string(), change)
    });
    for written in shard.write_batch(docs.collect()) {
        written.unwrap();
    }
    engine.refresh("a").unwrap();
    engine
}

/// Searches with `limit`; the reason when it is refused.
fn refused(engine: &Engine, aggs: &Value, limit: u64) -> Option<String> {
    set_limit(limit);
    let before = stats().1;
    let node = json_tree::parse(&json!({"size": 0, "aggs": aggs}).to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let answer = search::search(&engine.targets("a").unwrap(), &request);
    let error = answer.map(|_| ()).err()?;
    assert_eq!(stats().1, before, "a refused search gives everything back");
    // The cause is in the failed shards, or in the error around them.
    let text = format!("{error:?}");
    let at = text.find("[request] Data too large").unwrap_or_default();
    Some(text[at..].to_owned())
}

/// How near to the least limit [`least`] stops.
const STEP: u64 = 64;

/// The least limit with which the reason to refuse `aggs` is no longer one that `holds`, or up to [`STEP`] more.
fn least(engine: &Engine, aggs: &Value, holds: impl Fn(&str) -> bool) -> u64 {
    let (mut low, mut high) = (0, 1 << 30);
    while high - low > STEP {
        let middle = u64::midpoint(low, high);
        match refused(engine, aggs, middle) {
            Some(reason) if holds(&reason) => low = middle,
            _ => high = middle,
        }
    }
    high
}

#[test]
fn every_aggregation_counts_what_it_keeps() {
    // The same search is asked again and again, and a kept answer takes no memory to find.
    repeated::set(false, 0);
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let each = |inner: Value| json!({"a": {"terms": {"field": "k", "size": DOCUMENTS}, "aggs": {"b": inner}}});
    let collected = |inner: Value| {
        least(&engine, &each(inner), |reason| {
            reason.contains("[aggregations]")
        })
    };
    let shown = |inner: Value| least(&engine, &each(inner), |_| true);
    let documents = u64::try_from(DOCUMENTS).unwrap();
    let ranges: Vec<Value> = (0..100).map(|n| json!({"from": n})).collect();
    let quantiles: Vec<usize> = (1..100).collect();
    let filters: serde_json::Map<String, Value> = (0..100)
        .map(|n| (n.to_string(), json!({"range": {"n": {"gte": n}}})))
        .collect();
    let small = json!({"avg": {"field": "n"}});
    let nested = json!({"nested": {"path": "o"}, "aggs": {"c": {"terms": {"field": "o.v"}}}});

    // Where each document's objects start is kept for later searches: 4 bytes a document.
    assert_eq!(refused(&engine, &each(nested.clone()), 1 << 30), None);
    assert_eq!(FIELDDATA.stats().used, 4 * (documents + 1));

    let least_of_all = collected(small.clone());

    // Two limits are each up to a step too high, so their difference may be a step too low.
    let for_each = |grown: u64| (grown + STEP) / documents;

    // Bytes for each of the terms' buckets, besides what an `avg` in it keeps.
    for (name, inner, expected) in [
        (
            "range",
            json!({"range": {"field": "n", "ranges": ranges}}),
            100 * 32,
        ),
        (
            "filters",
            json!({"filters": {"filters": filters}}),
            100 * 32,
        ),
        ("filter", json!({"filter": {"match_all": {}}}), 32),
        // With 8 for each of the field's 180 points, which are read once for all buckets.
        ("geo_bounds", json!({"geo_bounds": {"field": "point"}}), 93),
        ("percentiles", json!({"percentiles": {"field": "n"}}), 200),
        // Counted by number until its one bucket is made.
        ("terms", json!({"terms": {"field": "k"}}), 140),
        // With 20 for each of the field's 300 texts, which are read once for all buckets.
        (
            "terms with a missing value",
            json!({"terms": {"field": "k", "missing": "none"}}),
            728,
        ),
        // Read from columns, so without the objects themselves.
        ("nested", nested, 944),
    ] {
        let grown = collected(inner) - least_of_all;
        assert_eq!(for_each(grown), expected, "{name}");
    }

    // What a metric shows inside its own result counts too.
    let many = json!({"percentiles": {"field": "n", "percents": quantiles}});
    let few = json!({"percentiles": {"field": "n", "percents": [50]}});
    let grown = shown(many) - shown(few.clone());
    assert_eq!(for_each(grown), 11_808);
    let grown = shown(few) - shown(small);
    assert_eq!(for_each(grown), 920);

    // A search that is past the limit stops: these buckets would take 100 MB and more.
    let inner = json!({"range": {"field": "n", "ranges": ranges}, "aggs": {"c": {"range": {"field": "n", "ranges": ranges}}}});
    let reason = refused(&engine, &each(inner), 2 << 20).expect("past the limit");
    let wanted = reason.split(&['[', '/'][..]).nth(5).unwrap();
    let wanted: u64 = wanted.trim().parse().expect(&reason);
    assert!(wanted < 8 << 20, "{reason}");
}
