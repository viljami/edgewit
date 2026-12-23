//! The `completion` field and its suggester: the texts of an index that start as a search does, those of the highest weight
//! first. <https://docs.opensearch.org/3.10/search-plugins/searching-data/autocomplete/#completion-suggester>

mod analysis;
mod contexts;
mod field;
mod fuzzy;
mod options;
mod ranking;

use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use crate::{
    call::call,
    index::{put_index, unique_name},
};

/// An index of `shards` shards whose fields are `properties`, with `docs`, numbered from 0.
async fn index(shards: u32, properties: Value, docs: &[Value]) -> String {
    let index = unique_name("completed");
    let body = json!({
        "settings": {
            "number_of_shards": shards,
            "number_of_replicas": 0,
            "analysis": {
                "filter": {
                    "same": {"type": "synonym_graph", "synonyms": ["ny, new york", "fast, quick"]},
                    "no_the": {"type": "stop", "stopwords": ["the", "of"]},
                },
                "analyzer": {
                    "same": {"tokenizer": "standard", "filter": ["lowercase", "same"]},
                    "no_the": {"tokenizer": "standard", "filter": ["lowercase", "no_the"]},
                },
            },
        },
        "mappings": {"properties": properties},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    for (i, doc) in docs.iter().enumerate() {
        let (status, answer) = add(&index, &i.to_string(), doc).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    index
}

/// Adds `doc` under `id`, and shows it to searches.
async fn add(index: &str, id: &str, doc: &Value) -> (StatusCode, Value) {
    let path = format!("/{index}/_doc/{id}?refresh=true");
    call("PUT", &path, Some(&doc.to_string())).await
}

/// A suggestion of the texts of `s` that start with `prefix`, with these `options`.
fn starting(prefix: &str, options: &Value) -> Value {
    with(json!({"prefix": prefix}), options)
}

/// A suggestion from the completion field `s` for a `text`, with these `options`.
fn with(mut text: Value, options: &Value) -> Value {
    let mut completion = json!({"field": "s", "size": 20});
    for (name, value) in options.as_object().into_iter().flatten() {
        completion[name] = value.clone();
    }
    text["completion"] = completion;
    text
}

/// The error of an answer, or what it suggests: the text and its place, and each option's text, document and score.
fn shown(status: StatusCode, answer: &Value) -> Value {
    let suggested = &answer["suggest"]["s"];
    let Some(entries) = suggested.as_array() else {
        return super::shown(status, answer);
    };
    assert_eq!(entries.len(), 1, "{answer}");
    let entry = &entries[0];
    let options = entry["options"].as_array().unwrap().iter().map(|option| {
        let place = format!("{} {}", option["_id"].as_str().unwrap(), option["_score"]);
        json!(format!("{}: {place}", option["text"].as_str().unwrap()))
    });
    let place = format!("{}+{} {}", entry["offset"], entry["length"], entry["text"]);
    json!([place, options.collect::<Vec<_>>()])
}

/// What each of `suggestions` gives on `index`.
async fn suggested(index: &str, suggestions: Vec<(&str, Value)>) -> Value {
    let mut all = Map::new();
    for (name, suggestion) in suggestions {
        let body = json!({"suggest": {"s": suggestion}}).to_string();
        let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        all.insert(name.to_owned(), shown(status, &answer));
    }
    Value::Object(all)
}
