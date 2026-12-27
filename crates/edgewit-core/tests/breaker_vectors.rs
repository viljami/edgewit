//! What a search for near vectors counts towards the memory limit (ADR 0103, 0187): every document that a limit on the
//! distance finds. The limit is the process's, so this file holds one test and runs alone.

use std::sync::Arc;

use edgewit_core::{
    breaker::{set_limit, stats},
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    engine::Engine,
    json_tree,
    search::{self, request},
    shard::{Change, Decide},
};
use serde_json::{Value, json};

const DOCUMENTS: usize = 20_000;

fn engine(dir: &std::path::Path) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    engine.recover().unwrap();
    let vector = json!({"type": "knn_vector", "dimension": 1});
    let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": {"v": vector}}});
    let body = CreateBody::parse(body.to_string().as_bytes()).unwrap();
    let meta = IndexMeta {
        settings: body.settings,
        mappings: body.mappings,
        ..IndexMeta::new("a").unwrap()
    };
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("a", "0").unwrap();
    let docs = (0..DOCUMENTS).map(|n| {
        let source = json!({"v": [n]}).to_string();
        let change: Decide<'_> = Box::new(move |_| Ok(Change::Index(source)));
        (n.to_string(), change)
    });
    for written in shard.write_batch(docs.collect()) {
        written.unwrap();
    }
    engine.refresh("a").unwrap();
    engine
}

/// What took too much memory in a search with `query`, when it is refused.
fn refused(engine: &Engine, query: &Value) -> Option<String> {
    let node = json_tree::parse(&json!({"query": query}).to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let answer = search::search(&engine.targets("a").unwrap(), &request);
    assert_eq!(stats().1, 0, "a search gives everything back");
    let error = format!("{:?}", answer.err()?);
    let (_, what) = error
        .split_once("[request] Data too large, data for [")
        .unwrap_or_else(|| panic!("{error}"));
    what.split_once(']').map(|(what, _)| what.to_owned())
}

#[test]
fn what_a_search_for_near_vectors_finds_counts() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let every = json!({"knn": {"v": {"vector": [0], "max_distance": 1e12}}});
    let several = json!({"bool": {"should": vec![every.clone(); 20]}});
    let nearest = json!({"knn": {"v": {"vector": [0], "k": 10}}});
    let scored = json!({"script_score": {"query": {"match_all": {}}, "script": {
        "lang": "knn", "source": "knn_score",
        "params": {"field": "v", "query_value": [0], "space_type": "l2"},
    }}});

    let too_large = |limit: u64, queries: &[&Value]| -> Vec<Option<String>> {
        set_limit(limit);
        let queries = queries.iter();
        queries.map(|query| refused(&engine, query)).collect()
    };
    let vectors = Some("the nearest vectors".to_owned());

    // 20,000 documents take 240 kB while they are found, and then room for 32,768 of 8 bytes, 262 kB, for as long as the
    // search runs.
    let found = too_large(2 << 20, &[&every, &several, &nearest, &scored]);
    assert_eq!(found, [None, vectors.clone(), None, None]);
    let found = too_large(250 << 10, &[&every, &nearest, &scored]);
    assert_eq!(found, [vectors.clone(), None, Some("knn_score".to_owned())]);
    let found = too_large(200 << 10, &[&every, &nearest, &scored]);
    assert_eq!(found, [vectors.clone(), None, vectors]);
}
