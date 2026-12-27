//! An index of 200 documents over one segment and over four, for what must not change with the way that they are counted.

use std::sync::Arc;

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

pub struct Visits {
    _dir: TempDir,
    engine: Engine,
}

/// Four indices of one shard each: `one` has a segment, `many` has four, `other` has other values, and `none` nothing.
pub fn visits() -> Visits {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    for (name, refreshes, first) in [
        ("one", 1000, 0),
        ("many", 50, 0),
        ("other", 1000, 150),
        ("none", 0, 0),
    ] {
        let mut meta = IndexMeta::new(name).unwrap();
        let properties = json!({
            "k": {"type": "keyword"}, "g": {"type": "keyword"}, "tags": {"type": "keyword"}, "n": {"type": "long"},
            "ns": {"type": "long"}, "x": {"type": "double"}, "ok": {"type": "boolean"}, "far": {"type": "long"},
            "when": {"type": "date"},
        });
        meta.mappings = Mappings::parse(&json!({"properties": properties})).unwrap();
        engine.catalog().create(meta).unwrap();
        if refreshes == 0 {
            continue;
        }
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
    pub fn aggregate(&self, expr: &str, aggs: &Value) -> Value {
        let body = json!({"size": 0, "query": {"range": {"far": {"gte": 0}}}, "aggs": aggs});
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        let result = search::search(&self.engine.targets(expr).unwrap(), &request).unwrap();
        Value::Object(result.aggregations.unwrap())
    }
}
