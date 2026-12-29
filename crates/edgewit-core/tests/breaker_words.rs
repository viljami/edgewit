//! A search counts the words it reads for `fielddata` towards its memory. The limit is the process's, so this file holds
//! one test and runs alone.

use std::sync::Arc;

use edgewit_core::{
    breaker::{kinds::FIELDDATA, set_limit},
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::ErrorKind,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::{Change, Decide},
};
use serde_json::json;

#[test]
fn the_words_of_a_text_count_until_they_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    let mapping = json!({"properties": {"t": {"type": "text", "fielddata": true}}});
    meta.mappings = Mappings::parse(&mapping).unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("a", "0").unwrap();
    let words: Vec<String> = (0..100).map(|n| format!("w{n}")).collect();
    let source = json!({"t": words.join(" ")}).to_string();
    let docs = (0..1000).map(|n| {
        let source = source.clone();
        let change: Decide<'_> = Box::new(move |_| Ok(Change::Index(source)));
        (n.to_string(), change)
    });
    for written in shard.write_batch(docs.collect()) {
        written.unwrap();
    }
    engine.refresh("a").unwrap();
    let search = || {
        let body = json!({"size": 0, "aggs": {"t": {"terms": {"field": "t", "size": 1}}}});
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        search::search(&engine.targets("a").unwrap(), &request)
    };

    // 100,000 words at their places take 3.2 MB while the column is built.
    set_limit(2 << 20);
    let error = search().map(|_| ()).expect_err("past the limit");
    let cause = error.detail.and_then(|detail| detail.cause).unwrap();
    assert_eq!(cause.kind, ErrorKind::CircuitBreakingException);
    assert_eq!(
        FIELDDATA.stats().used,
        0,
        "nothing is kept of a column that was not finished"
    );

    set_limit(8 << 20);
    assert!(search().is_ok(), "it fits");
    let kept = FIELDDATA.stats().used;
    assert!(
        (50_000..500_000).contains(&kept),
        "the column is kept: {kept}"
    );

    set_limit(2 << 20);
    assert!(search().is_ok(), "the kept column is not built again");
}
