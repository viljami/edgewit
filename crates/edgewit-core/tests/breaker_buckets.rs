//! A search of one shard counts its buckets until it has shown them. The limit is the process's, so this file holds one
//! test and runs alone.

use std::sync::Arc;

use edgewit_core::{
    breaker::set_limit,
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::ErrorKind,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::{Change, Decide},
};
use serde_json::json;

const VALUES: usize = 3000;

#[test]
fn buckets_count_until_they_are_shown() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {"k": {"type": "keyword"}}})).unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("a", "0").unwrap();
    let docs = (0..VALUES).map(|n| {
        let source = json!({"k": format!("value-{n:04}")}).to_string();
        let change: Decide<'_> = Box::new(move |_| Ok(Change::Index(source)));
        (n.to_string(), change)
    });
    for written in shard.write_batch(docs.collect()) {
        written.unwrap();
    }
    engine.refresh("a").unwrap();
    let search = |size: usize| {
        let body = json!({"size": 0, "aggs": {"k": {"terms": {"field": "k", "size": size}}}});
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        search::search(&engine.targets("a").unwrap(), &request)
    };

    // The shown buckets take about 2.3 MB and the counted ones 0.6 MB: only both together pass the limit.
    set_limit(5 << 19);
    let error = search(VALUES).map(|_| ()).expect_err("past the limit");
    let cause = error.detail.and_then(|detail| detail.caused_by).unwrap();
    assert_eq!(cause.kind, ErrorKind::CircuitBreakingException);
    assert!(search(10).is_ok(), "the counted buckets alone fit");
    set_limit(3 << 20);
    assert!(search(VALUES).is_ok(), "both fit");
}
