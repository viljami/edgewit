//! `script_score` with `knn_score`: the documents of any query, scored by how near their vectors are.
//! <https://docs.opensearch.org/3.10/vector-search/vector-search-techniques/knn-score-script/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{knn_query::found, transcript::Transcript};

/// Documents with vectors of each type, in an index that only scripts search.
async fn index(prefix: &str) -> Transcript {
    let vector = |data_type: &str, dimension: usize| json!({"type": "knn_vector", "dimension": dimension, "data_type": data_type});
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "k": {"type": "keyword"},
            "f": vector("float", 2),
            "y": vector("byte", 2),
            "b": vector("binary", 8),
            "n": {"type": "nested", "properties": {"f": vector("float", 2)}},
        }},
    });
    let mut t = Transcript::create(prefix, &body).await;
    let docs = [
        json!({"k": "a", "f": [1, 1], "y": [1, 1], "b": [7], "n": [{"f": [1, 1]}, {"f": [3, 3]}]}),
        json!({"k": "a", "f": [2, 2], "y": [-1, 5], "b": [0]}),
        json!({"k": "b", "f": [3, 3.5], "b": [-1], "n": {"f": [2, 1]}}),
        json!({"k": "b", "f": [0, 0]}),
        json!({"k": "c"}),
    ];
    let mut bulk = String::new();
    for (id, doc) in docs.iter().enumerate() {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    t
}

/// Every document scored by `knn_score` with `params`.
fn scored(params: &Value) -> Value {
    json!({"query": {"script_score": {
        "query": {"match_all": {}}, "script": {"lang": "knn", "source": "knn_score", "params": params},
    }}})
}

/// By the vector in `field` from `value`, in `space`.
fn by(field: &str, value: &Value, space: &str) -> Value {
    scored(&json!({"field": field, "query_value": value, "space_type": space}))
}

#[tokio::test]
async fn documents_are_scored_by_nearness() {
    let of = json!([1, 1]);
    let mut searches: Vec<Value> = ["l2", "cosinesimil", "innerproduct", "l1", "linf", "L2"]
        .map(|space| by("f", &of, space))
        .to_vec();
    let mut limited = by("f", &of, "l2");
    limited["query"]["script_score"]["min_score"] = json!(0.3);
    limited["query"]["script_score"]["boost"] = json!(2);
    let mut some = by("f", &of, "l2");
    some["query"]["script_score"]["query"] = json!({"term": {"k": "b"}});
    let mut inner = by("n.f", &of, "l2");
    inner["query"] = json!({"nested": {"path": "n", "score_mode": "max", "query": inner["query"]}});
    searches.extend([
        by("y", &of, "l2"),
        by("b", &json!([3]), "hamming"),
        limited,
        some,
        inner,
        by("n.f", &of, "l2"),
        by("zz", &of, "l2"),
    ]);
    let mut t = index("script-score").await;
    let lines = found(&mut t, searches).await;
    t.finish().await;
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn scripts_that_are_refused() {
    let of = json!([1, 1]);
    let with = |body: Value| json!({"query": {"script_score": body}});
    let all = json!({"match_all": {}});
    let script = json!({"lang": "knn", "source": "knn_score"});
    let searches = vec![
        scored(&json!({})),
        scored(&json!({"field": "f", "query_value": [1, 1]})),
        scored(&json!({"query_value": [1, 1], "space_type": "l2"})),
        scored(&json!({"field": "f", "space_type": "l2"})),
        by("f", &of, "foo"),
        by("f", &of, "hamming"),
        by("k", &of, "l2"),
        by("f", &json!([1]), "l2"),
        by("f", &json!([0, 0]), "cosinesimil"),
        by("y", &json!([1.5, 1]), "l2"),
        with(json!({"query": all, "script": {"lang": "knn", "source": "foo"}})),
        with(json!({})),
        with(json!({"query": all})),
        with(json!({"script": script})),
        with(json!([])),
        with(json!({"query": all, "script": script, "x": 1})),
        with(json!({"query": all, "script": 5})),
        with(json!({"query": all, "script": {"lang": "knn"}})),
        with(json!({"query": all, "script": {"lang": "knn", "source": "knn_score", "x": 1}})),
        with(json!({"query": all, "script": script, "min_score": "x"})),
        with(json!({"query": all, "script": script, "min_score": []})),
    ];
    let mut t = index("script-refused").await;
    let lines = found(&mut t, searches).await;
    t.finish().await;
    assert_json_snapshot!(lines);
}
