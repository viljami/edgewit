//! What a query compares with a field when its text is not simply one word of it, as OpenSearch 3.10.1 does.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

mod exists;
mod star;
mod values;

/// The hits of `query` as `id:score`, best last. `e` has the analyzer `english` and `s` `stop`; `t` keeps every word.
async fn search(query: &Value) -> String {
    let index = filled().await;
    let search = json!({"query": query, "sort": ["_score", {"n": "asc"}]}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&search)).await;
    delete_index_quietly(&index).await;

    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let found: Vec<String> = hits
        .map(|hit| {
            let score = hit["_score"].as_f64().unwrap();
            format!("{}:{score:.3}", hit["_id"].as_str().unwrap())
        })
        .collect();
    found.join(" ")
}

/// Why `query` is refused.
async fn refusal(query: &Value) -> String {
    let index = filled().await;
    let search = json!({"query": query}).to_string();
    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&search)).await;
    delete_index_quietly(&index).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let reason = answer["error"]["root_cause"][0]["reason"].as_str();
    reason.unwrap().to_owned()
}

/// An index with five documents, `0` to `4`.
async fn filled() -> String {
    let index = unique_name("words-and-values");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "e": {"type": "text", "analyzer": "english"},
        "s": {"type": "text", "analyzer": "stop"},
        "t": {"type": "text"},
        "k": {"type": "keyword"},
        "n": {"type": "integer"},
        "l": {"type": "long"},
        "x": {"type": "double"},
        "d": {"type": "date"},
        "i": {"type": "ip"},
        "b": {"type": "boolean"},
        "o": {"properties": {"p": {"type": "keyword"}, "q": {"type": "text"}}},
        "ne": {"type": "nested", "properties": {"z": {"type": "keyword"}}},
        "a": {"type": "alias", "path": "n"},
        "u": {"type": "keyword", "normalizer": "lowercase"},
        "h": {"type": "float"},
        "c": {"type": "scaled_float", "scaling_factor": 10},
    }}});
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let documents = [
        json!({"e": "the quick fox", "s": "the quick fox", "t": "the quick fox", "k": "fox", "n": 0, "l": 7, "x": 0.5, "h": 1.5, "c": 1.5, "u": "Fox", "o": {"p": "one"}}),
        json!({"e": "quick", "s": "quick", "t": "quick", "k": "quick", "n": 1, "d": "2024-01-01", "o": {"q": "two"}}),
        json!({"e": "a fox and the dog", "s": "a fox and the dog", "t": "a fox and the dog", "n": 2, "i": "10.0.0.1", "ne": [{"z": "in"}]}),
        json!({"e": "the", "s": "the", "t": "the", "n": 3, "b": true}),
        json!({"e": "dog", "s": "dog", "t": "dog", "k": "dog", "n": 4, "x": 16}),
    ];
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/{index}/_doc/{id}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    index
}
