use std::sync::Arc;

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::ErrorKind,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::Change,
};

const MEMORY: usize = 15 << 20;

/// An engine with indices `a` and `b`, each holding numbered documents with a keyword and a number.
struct Indices {
    _dir: TempDir,
    engine: Engine,
}

impl Indices {
    fn aggregate(&self, expr: &str, aggs: &Value) -> Result<Value, crate::error::IndexError> {
        let body = json!({"size": 0, "aggs": aggs}).to_string();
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

#[rstest]
fn a_keyword_cannot_be_averaged(indices: Indices) {
    let error = indices
        .aggregate("a", &json!({"m": {"avg": {"field": "k"}}}))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::SearchPhaseExecutionException);
}
