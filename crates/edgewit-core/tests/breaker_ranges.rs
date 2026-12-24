//! A histogram of a range without an end fails before it makes its buckets. The limit is the process's, so this file holds
//! one test and runs alone.

use std::sync::Arc;

use edgewit_core::{
    breaker::set_limit,
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::ErrorKind,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::Change,
};
use serde_json::{Value, json};

#[test]
fn a_range_without_an_end_has_too_many_buckets() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    let kinds = ["long_range", "double_range", "date_range"];
    let fields = kinds.map(|kind| (kind.to_owned(), json!({ "type": kind })));
    let fields: serde_json::Map<String, Value> = fields.into_iter().collect();
    meta.mappings = Mappings::parse(&json!({ "properties": fields })).unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("a", "0").unwrap();
    let open = json!({"gte": 0});
    let source = json!({"long_range": open, "double_range": open, "date_range": open}).to_string();
    shard.write("0", |_| Ok(Change::Index(source))).unwrap();
    engine.refresh("a").unwrap();
    let search = |agg: Value| {
        let body = json!({"size": 0, "aggs": {"x": agg}});
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        let found = search::search(&engine.targets("a").unwrap(), &request)?;
        Ok(found.aggregations.unwrap()["x"]["buckets"]
            .as_array()
            .unwrap()
            .len())
    };
    let numbers = |field: &str| json!({"field": field, "interval": 5});
    let years = json!({"field": "date_range", "calendar_interval": "year"});

    set_limit(1 << 30);
    for agg in [
        json!({"histogram": numbers("long_range")}),
        json!({"histogram": numbers("double_range")}),
        json!({"date_histogram": years}),
    ] {
        let error: edgewit_core::error::IndexError = search(agg.clone()).expect_err("no end");
        let cause = error.detail.and_then(|detail| detail.cause).unwrap();
        assert_eq!(cause.kind, ErrorKind::CircuitBreakingException, "{agg}");
    }
    let mut bounded = numbers("long_range");
    bounded["hard_bounds"] = json!({"max": 50_000});
    assert_eq!(search(json!({"histogram": bounded})), Ok(10_001));
}
