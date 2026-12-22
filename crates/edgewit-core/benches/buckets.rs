//! How long aggregations take whose buckets are pairs of values: `terms` inside `terms`, `composite` and `multi_terms`
//! over 1,000,000 documents with 1,000 values in each of two keyword fields, which is most of a million buckets.
//!
//! `cargo bench -p edgewit-core --bench buckets`

use std::{sync::Arc, time::Instant};

use edgewit_core::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::{Change, Decide},
};
use serde_json::{Value, json};

const DOCS: u64 = 1_000_000;
/// The distinct values of each field.
const VALUES: u64 = 1_000;
/// The documents written at a time.
const BATCH: usize = 10_000;
/// How often each search runs; the fastest counts.
const RUNS: usize = 5;

fn main() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 64 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("logs").unwrap();
    let keyword = json!({"type": "keyword"});
    meta.mappings = Mappings::parse(
        &json!({"properties": {"host": keyword, "path": keyword, "bytes": {"type": "long"}}}),
    )
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let mut random = 7_u64;
    let mut next = |below: u64| {
        // xorshift: the same documents on every run.
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random % below
    };
    let (_, shard) = engine.index_for("logs", "0").unwrap();
    for start in (0..DOCS).step_by(BATCH) {
        let mut batch: Vec<(String, Decide<'_>)> = Vec::with_capacity(BATCH);
        for n in start..start + BATCH as u64 {
            let source = json!({
                "host": format!("host-{:04}", next(VALUES)), "path": format!("/path/{:04}", next(VALUES)),
                "bytes": next(5000),
            });
            batch.push((
                n.to_string(),
                Box::new(move |_| Ok(Change::Index(source.to_string()))),
            ));
        }
        for written in shard.write_batch(batch) {
            written.unwrap();
        }
    }
    engine.refresh("logs").unwrap();

    let terms = |field: &str| json!({"terms": {"field": field}});
    let source = |field: &str| json!({field: {"terms": {"field": field}}});
    let bytes = json!({"bytes": {"sum": {"field": "bytes"}}});
    let mut nested = terms("host");
    nested["aggs"] = json!({"path": terms("path")});
    let mut summed = nested.clone();
    summed["aggs"]["path"]["aggs"] = bytes.clone();
    let composite = json!({"composite": {"sources": [source("host"), source("path")]}});
    let multi = json!({"multi_terms": {"terms": [{"field": "host"}, {"field": "path"}]}});
    let shapes: [(&str, Value); 5] = [
        ("terms in terms", nested),
        ("terms in terms, with a sum", summed),
        ("composite", composite.clone()),
        ("composite, with a sum", {
            let mut summed = composite;
            summed["aggs"] = bytes;
            summed
        }),
        ("multi_terms", multi),
    ];
    let (targets, _) = engine.search_targets("logs").unwrap();
    for (name, aggregation) in shapes {
        let body = json!({"size": 0, "aggs": {"buckets": aggregation}}).to_string();
        let node = json_tree::parse(&body).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        let fastest = (0..RUNS).map(|_| {
            let start = Instant::now();
            search::search(&targets, &request).unwrap();
            start.elapsed()
        });
        println!("{name:28} {:>8.1?}", fastest.min().unwrap_or_default());
    }
}
