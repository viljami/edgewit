//! `sparse_vector` fields and `neural_sparse` queries on them as OpenSearch 3.10.1 answers them (ADR 0512).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/sparse-vector/>
//!
//! OpenSearch refuses a vector without tokens once the index has one with some, and finds nothing through an alias of the
//! field: what Edgewit does there is in the tests of `edgewit-core`.

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

fn refusal(answer: &Value) -> Value {
    let error = &answer["error"];
    let shard = &error["failed_shards"][0]["reason"]["caused_by"];
    json!([
        error["type"],
        error["reason"],
        error["caused_by"]["reason"],
        shard["reason"]
    ])
}

/// A field with the method `seismic` and its `parameters`.
fn seismic(parameters: &Value) -> Value {
    json!({"type": "sparse_vector", "method": {"name": "seismic", "parameters": parameters}})
}

/// An index with a sparse vector, in the document and in nested objects, and five documents.
async fn index() -> String {
    let name = unique_name("sparse-vectors");
    let body = json!({
        "settings": {"number_of_shards": 1},
        "mappings": {"properties": {
            "v": seismic(&json!({})),
            "t": {"type": "keyword"},
            "y": {"type": "long"},
            "x": {"type": "text"},
            "o": {"type": "nested", "properties": {"v": seismic(&json!({}))}},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let documents = [
        json!({"v": {"1": 1.5, "2": 0.5}, "t": "red", "y": 1, "x": "one"}),
        json!({"v": {"1": 0.25, "3": "2"}, "t": "blue", "y": 2, "o": [{"v": {"1": 1}}, {"v": {"1": 3}}]}),
        json!({"v": {"2": 4, "4": null}, "t": "red", "y": 3}),
        json!({"v": {"7": 1}, "t": "blue", "y": 4, "o": {"v": {"2": 5}}}),
        json!({"t": "red", "y": 5}),
    ];
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/{name}/_doc/{id}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    name
}

/// What the searches with these bodies find: ids, scores and fields, or why not.
async fn answers(name: &str, bodies: Vec<Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for body in bodies {
        let path = format!("/{name}/_search?_source=false");
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        let said = if status == StatusCode::OK {
            let hits = answer["hits"]["hits"].as_array().unwrap().iter();
            let hits = hits.map(|hit| json!([hit["_id"], hit["_score"], hit["fields"]]));
            json!([hits.collect::<Vec<_>>(), answer["aggregations"]])
        } else {
            refusal(&answer)
        };
        out.push(json!([body, said]));
    }
    out
}

/// A `neural_sparse` query on `v`.
fn sparse(query: &Value) -> Value {
    json!({"query": {"neural_sparse": {"v": query}}})
}

#[tokio::test]
async fn methods() {
    let mut fields: Vec<Value> = [
        json!({"n_postings": 100, "cluster_ratio": 0.2, "summary_prune_ratio": 0.5, "approximate_threshold": 1000,
            "quantization_ceiling_ingest": 2, "quantization_ceiling_search": 8.5}),
        json!({"n_postings": 0, "cluster_ratio": 1, "summary_prune_ratio": 2, "approximate_threshold": -1,
            "quantization_ceiling_ingest": 0, "quantization_ceiling_search": -2}),
        json!({"n_postings": "a", "cluster_ratio": "b", "approximate_threshold": 1.5, "quantization_ceiling_ingest": true}),
        json!({"n_postings": "10"}),
        json!({"n_postings": "0x10"}),
        json!({"n_postings": {"a": 1}}),
        json!({"quantization_ceiling_ingest": "2.5"}),
        json!({"x": 1}),
        json!({"forward_index": "x"}),
        json!({"clustering_batch_size": 1}),
        json!({"clustering_batch_size": 2}),
        json!(null),
        json!([1]),
    ]
    .iter()
    .map(seismic)
    .collect();
    for method in [
        json!(null),
        json!("seismic"),
        json!({}),
        json!({"name": null}),
        json!({"name": 1}),
        json!({"name": "hnsw"}),
        json!({"name": "seismic"}),
        json!({"name": "seismic", "x": 1}),
        json!({"name": "seismic", "engine": "lucene"}),
        json!({"name": "seismic", "engine": "native"}),
        json!({"name": "seismic", "engine": "faiss"}),
    ] {
        fields.push(json!({"type": "sparse_vector", "method": method}));
    }
    fields.push(json!({"type": "sparse_vector"}));
    for (name, value) in [
        ("index", json!(false)),
        ("store", json!(true)),
        ("boost", json!(2)),
        ("copy_to", json!("w")),
        ("null_value", json!(1)),
        ("doc_values", json!(false)),
        ("x", json!(1)),
    ] {
        let mut field = seismic(&json!({}));
        field[name] = value;
        fields.push(field);
    }
    let mut said = Vec::new();
    for field in fields {
        let name = unique_name("sparse-vectors");
        let body = json!({"mappings": {"properties": {"v": field}}}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}"), Some(&body)).await;
        let answer = if status == StatusCode::OK {
            let shown = ok("GET", &format!("/{name}/_mapping"), None).await;
            shown[&name]["mappings"]["properties"]["v"].clone()
        } else {
            refusal(&answer)
        };
        delete_index_quietly(&name).await;
        said.push(json!([field, answer]));
    }
    assert_json_snapshot!(said);
}

#[tokio::test]
async fn changed_methods() {
    let name = index().await;
    let mut said = Vec::new();
    for field in [
        seismic(&json!({})),
        seismic(&json!({"n_postings": 5})),
        json!({"type": "rank_features"}),
    ] {
        let body = json!({"properties": {"v": field}}).to_string();
        let (_, answer) = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        said.push(json!([field, answer["acknowledged"], refusal(&answer)]));
    }
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn documents_that_do_not_fit() {
    let name = index().await;
    let mut said = Vec::new();
    for vector in [
        json!("a"),
        json!(1),
        json!([1]),
        json!([{"1": 1}, {"2": 2}]),
        json!({"a": 1}),
        json!({"-1": 1}),
        json!({"1.5": 1}),
        json!({"3000000000": 1}),
        json!({"1": 0}),
        json!({"1": -1}),
        json!({"1": true}),
        json!({"1": "x"}),
        json!({"1": {"2": 1}}),
        json!({"1": [1]}),
        json!({"1": "2.5"}),
    ] {
        let body = json!({"v": vector}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}/_doc/9"), Some(&body)).await;
        let result = if status.is_success() {
            "fits".into()
        } else {
            refusal(&answer)
        };
        said.push(json!([vector, result]));
    }
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn tokens() {
    let name = index().await;
    let tokens = json!({"1": 2.0, "2": 1.0});
    let red = json!({"term": {"t": "red"}});
    let asked = [
        json!({"query_tokens": tokens}),
        json!({"query_tokens": tokens, "boost": 2}),
        json!({"query_tokens": tokens, "method_parameters": {}}),
        json!({"query_tokens": tokens, "method_parameters": {"k": 10, "top_n": 2, "heap_factor": 0.5}}),
        json!({"query_tokens": tokens, "method_parameters": {"filter": red}}),
        json!({"query_tokens": tokens, "method_parameters": {"filter": red}, "boost": 2}),
        json!({"query_tokens": tokens, "method_parameters": {"filter": {"term": {"t": "green"}}}}),
        json!({"query_tokens": tokens, "method_parameters": {"filter": {"bool": {"must": [{"range": {"y": {"gte": 2}}}]}}}}),
        json!({"query_tokens": {"99": 1}, "method_parameters": {"filter": {"match_all": {}}}}),
        json!({"query_tokens": {"a": 1}}),
        json!({"query_tokens": {"-1": 1}}),
        json!({"query_tokens": {"1": 0}}),
        json!({"query_tokens": {"1": 65}}),
        json!({"query_tokens": {"1": -1}}),
        json!({"query_text": "1 2", "analyzer": "standard"}),
        json!({"query_text": "one", "analyzer": "standard"}),
    ];
    let said = answers(&name, asked.iter().map(sparse).collect()).await;
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn other_searches() {
    let name = index().await;
    let tokens = json!({"1": 2.0, "2": 1.0});
    let sparse = |field: &str| json!({"neural_sparse": {field: {"query_tokens": tokens, "method_parameters": {}}}});
    let queries = [
        json!({"nested": {"path": "o", "score_mode": "max", "query": sparse("o.v")}}),
        json!({"bool": {"must": [sparse("v")], "filter": [{"term": {"t": "red"}}]}}),
        json!({"neural_sparse": {"x": {"query_tokens": tokens, "method_parameters": {"filter": {"match_all": {}}}}}}),
        sparse("none"),
        json!({"term": {"v": 1}}),
        json!({"match": {"v": "1"}}),
        json!({"exists": {"field": "v"}}),
        json!({"range": {"v": {"gte": 1}}}),
        json!({"prefix": {"v": "1"}}),
        json!({"wildcard": {"v": "*"}}),
    ];
    let mut bodies: Vec<Value> = queries.map(|query| json!({"query": query})).into();
    bodies.extend([
        json!({"sort": ["v"]}),
        json!({"size": 0, "aggs": {"a": {"terms": {"field": "v"}}}}),
        json!({"docvalue_fields": ["v"]}),
        json!({"fields": ["v"], "sort": ["y"]}),
    ]);
    let said = answers(&name, bodies).await;
    assert_json_snapshot!(said);
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=v"), None).await;
    assert_json_snapshot!("sparse_vector_capabilities", caps["fields"]);
    delete_index_quietly(&name).await;
}
