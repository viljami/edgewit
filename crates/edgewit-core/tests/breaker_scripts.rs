//! What the scripts of a `scripted_metric` keep counts as memory of the search. The limit is the process's, so this file
//! holds one test and runs alone.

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

const VALUES: usize = 400;

#[test]
fn the_states_of_scripts_count() {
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
    // Each bucket keeps `length` numbers in its state, or in the params that its script changes.
    let search = |script: &str, length: usize| {
        let metric = json!({"scripted_metric": {
            "params": {"length": length, "kept": []},
            "map_script": script,
            "combine_script": "1",
            "reduce_script": "states.size()",
        }});
        let terms = json!({"terms": {"field": "k", "size": VALUES}, "aggs": {"x": metric}});
        let body = json!({"size": 0, "aggs": {"k": terms}});
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        search::search(&engine.targets("a").unwrap(), &request)
    };

    // 400 states of 80 kB are 32 MB, and none of them alone is near the limit.
    set_limit(16 << 20);
    for script in [
        "state.kept = new long[params.length]",
        "params.kept.add(new long[params.length])",
    ] {
        let error = search(script, 10_000)
            .map(|_| ())
            .expect_err("past the limit");
        let cause = error.detail.and_then(|detail| detail.cause).unwrap();
        assert_eq!(cause.kind, ErrorKind::CircuitBreakingException, "{script}");
        assert!(
            search(script, 100).is_ok(),
            "400 states of 800 bytes fit: {script}"
        );
    }
}
