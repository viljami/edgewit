//! `knn` inside `nested`: documents with several vectors, found and scored by their nearest one.
//! <https://docs.opensearch.org/3.10/vector-search/specialized-operations/nested-search-knn/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{knn_query::found, transcript::Transcript};

/// Articles with a vector for each of their parts.
async fn articles(prefix: &str) -> Transcript {
    let vector = json!({"type": "knn_vector", "dimension": 2});
    let body = json!({
        "settings": {"index.knn": true, "number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "lang": {"type": "keyword"},
            "v": vector,
            "parts": {"type": "nested", "properties": {
                "kind": {"type": "keyword"},
                "v": vector,
                "notes": {"type": "nested", "properties": {"v": vector}},
            }},
        }},
    });
    let mut t = Transcript::create(prefix, &body).await;
    let part = |kind: &str, v: [i32; 2]| json!({"kind": kind, "v": v});
    let docs = [
        json!({"lang": "en", "parts": [part("intro", [1, 1]), part("body", [9, 9])], "v": [5, 5]}),
        json!({"lang": "fi", "parts": [part("intro", [2, 2]), part("body", [3, 3]), part("body", [4, 4])]}),
        json!({"lang": "en", "parts": [{"kind": "intro"}, part("body", [6, 6]), part("end", [3, 4])]}),
        json!({"lang": "en", "parts": {"kind": "intro", "v": [8, 1], "notes": [{"v": [1, 2]}, {"v": [4, 5]}]}}),
        json!({"lang": "en"}),
        json!({"lang": "fi", "parts": [part("intro", [-3, -3]), {"kind": "body", "notes": {"v": [5, 5]}}]}),
    ];
    let mut bulk = String::new();
    for (id, doc) in docs.iter().enumerate() {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    t
}

/// A `nested` search in `parts` for `query`, with more `params` of the `nested` query.
fn in_parts(query: &Value, params: Value) -> Value {
    let mut nested = json!({"path": "parts", "query": query});
    let Value::Object(params) = params else {
        panic!("parameters are an object");
    };
    for (name, value) in params {
        nested[name] = value;
    }
    json!({"query": {"nested": nested}})
}

/// A `knn` for the parts nearest to [4, 4], with more `params`.
fn near(params: Value) -> Value {
    let mut knn = json!({"vector": [4, 4]});
    let Value::Object(params) = params else {
        panic!("parameters are an object");
    };
    for (name, value) in params {
        knn[name] = value;
    }
    json!({"knn": {"parts.v": knn}})
}

#[tokio::test]
async fn a_document_is_scored_by_its_nearest_object() {
    let intro = json!({"term": {"parts.kind": "intro"}});
    let of_intros = json!({"nested": {"path": "parts", "query": intro}});
    let two = near(json!({"k": 2}));
    let searches = vec![
        in_parts(&near(json!({"k": 10})), json!({})),
        in_parts(&two, json!({})),
        in_parts(&two, json!({"score_mode": "max", "boost": 2})),
        in_parts(&two, json!({"score_mode": "sum"})),
        in_parts(&two, json!({"score_mode": "none"})),
        in_parts(
            &near(json!({"k": 2, "expand_nested_docs": true})),
            json!({}),
        ),
        in_parts(
            &near(json!({"k": 2, "expand_nested_docs": true})),
            json!({"score_mode": "sum"}),
        ),
        in_parts(
            &near(json!({"k": 2, "filter": {"term": {"lang": "en"}}})),
            json!({}),
        ),
        in_parts(&near(json!({"k": 2, "filter": of_intros})), json!({})),
        in_parts(
            &json!({"bool": {"must": [near(json!({"k": 3}))], "filter": [intro]}}),
            json!({}),
        ),
        in_parts(
            &json!({"constant_score": {"filter": two, "boost": 3}}),
            json!({"score_mode": "sum"}),
        ),
        json!({"query": {"bool": {
            "must": [in_parts(&two, json!({}))["query"]], "filter": [{"term": {"lang": "en"}}],
        }}}),
        json!({"query": near(json!({"k": 2}))}),
        in_parts(
            &json!({"knn": {"parts.notes.v": {"vector": [4, 4], "k": 2}}}),
            json!({}),
        ),
        json!({"query": {"nested": {
            "path": "parts.notes", "query": {"knn": {"parts.notes.v": {"vector": [4, 4], "k": 2}}},
        }}}),
        in_parts(&near(json!({"max_distance": 9})), json!({})),
        in_parts(&near(json!({"min_score": 0.3})), json!({})),
    ];
    let mut t = articles("knn-nested").await;
    let lines = found(&mut t, searches).await;
    t.finish().await;
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn inner_hits_show_the_objects_that_were_near() {
    let mut t = articles("knn-inner").await;
    let mut lines = Vec::new();
    for params in [json!({"k": 2}), json!({"k": 2, "expand_nested_docs": true})] {
        let body = in_parts(&near(params), json!({"inner_hits": {}})).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        for hit in answer["hits"]["hits"].as_array().unwrap() {
            for inner in hit["inner_hits"]["parts"]["hits"]["hits"]
                .as_array()
                .unwrap()
            {
                let (id, offset) = (&hit["_id"], &inner["_nested"]["offset"]);
                let (score, kind) = (&inner["_score"], &inner["_source"]["kind"]);
                lines.push(format!("{id} {offset} {score} {kind}"));
            }
        }
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}
