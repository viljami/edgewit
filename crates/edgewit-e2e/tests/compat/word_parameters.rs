//! The mapping parameters that say how the words of a field are indexed and weighed, as OpenSearch 3.10.1 answers them
//! (ADR 0209).
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/index/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

mod fielddata;
mod scores;

const TEXTS: [&str; 7] = [
    "the quick fox",
    "quick quick brown dog",
    "a fox and the quick brown fox and the dog",
    "the",
    "dog dogs dogma",
    "quick fox quick fox",
    "quick fox fox fox fox fox fox jumps over many other words here in this text",
];

/// An index with one shard whose documents, numbered from 0 as their `n` is, have each of `texts` in every one of `fields`.
async fn index_of(name: &str, fields: &Map<String, Value>, texts: &[Value]) -> String {
    let index = unique_name(name);
    let mut mapped = fields.clone();
    mapped.insert("n".to_owned(), json!({"type": "long"}));
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": mapped},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), 200);
    for (id, text) in texts.iter().enumerate() {
        let mut source: Map<String, Value> = fields
            .keys()
            .map(|field| (field.clone(), text.clone()))
            .collect();
        source.insert("n".to_owned(), id.into());
        put(&index, &id.to_string(), &source.into()).await;
    }
    index
}

async fn put(index: &str, id: &str, source: &Value) {
    let path = format!("/{index}/_doc/{id}?refresh=true");
    let (status, _) = call("PUT", &path, Some(&source.to_string())).await;
    assert_eq!(status, StatusCode::CREATED);
}

/// The reason in `answer`, with those under it, `index` left out.
fn reasons(answer: &Value, index: &str) -> Value {
    let error = &answer["error"];
    let shard = &error["root_cause"][0]["reason"];
    let texts = [&error["reason"], shard].map(|reason| {
        let reason = reason.as_str().unwrap_or_default();
        reason.replace(index, "INDEX")
    });
    json!(texts)
}

/// The field as `GET` shows it, or why it is refused.
async fn mapped(kind: &str, parameters: &Value) -> Value {
    let index = unique_name("word-parameters");
    let body = json!({"mappings": {"properties": {"f": field(kind, parameters)}}}).to_string();
    let (status, answer) = call("PUT", &format!("/{index}"), Some(&body)).await;
    if status != StatusCode::OK {
        return reasons(&answer, &index);
    }
    shown(&index).await
}

async fn shown(index: &str) -> Value {
    let shown = ok("GET", &format!("/{index}/_mapping"), None).await;
    delete_index_quietly(index).await;
    shown[index]["mappings"]["properties"]["f"].clone()
}

fn field(kind: &str, parameters: &Value) -> Value {
    let mut field = parameters.clone();
    field["type"] = kind.into();
    field
}

/// Each value of each parameter, on a `text` field and on some others.
#[rstest]
#[case::boost("boost", json!([1, 1.5, "1.1", 0, -1, 0.300_000_01, "x", true]))]
#[case::fielddata("fielddata", json!([true, false, "true", "x", null, 1]))]
#[case::index_options("index_options", json!(["positions", "docs", "freqs", "offsets", "x", 1]))]
#[case::index_phrases("index_phrases", json!([true, false, "true", "x", null, 1]))]
#[case::index_prefixes("index_prefixes", json!([
    null, {}, {"min_chars": 1}, {"max_chars": 19}, {"min_chars": "3", "max_chars": "3"}, {"min_chars": null},
    {"min_chars": 6}, {"min_chars": 0}, {"max_chars": 20}, {"max_chars": 1}, {"min_chars": 2.5}, {"min_chars": "x"},
    {"x": 1, "y": "a"},
]))]
#[case::norms("norms", json!([true, false, "false", "x"]))]
#[case::similarity("similarity", json!(["BM25", "boolean", "classic", "x", 1, null]))]
#[case::term_vector("term_vector", json!([
    "no", "yes", "with_positions", "with_offsets", "with_positions_offsets", "with_positions_payloads",
    "with_positions_offsets_payloads", "x", true, null,
]))]
#[tokio::test]
async fn values(#[case] parameter: &str, #[case] given: Value) {
    let mut seen = Vec::new();
    for value in given.as_array().unwrap() {
        let mut answers = Map::new();
        for kind in ["text", "match_only_text", "keyword"] {
            let parameters = json!({ parameter: value });
            // What the two servers differ in is in Edgewit's own tests.
            if kind == "keyword" && parameters == json!({"index_options": "freqs"}) {
                continue;
            }
            answers.insert(kind.to_owned(), mapped(kind, &parameters).await);
        }
        seen.push(json!({"value": value, "answers": answers}));
    }
    insta::with_settings!({snapshot_suffix => parameter}, {
        assert_json_snapshot!("values", seen);
    });
}

/// Every parameter on types that do not have it.
#[tokio::test]
async fn other_types() {
    let mut seen = Map::new();
    for kind in ["long", "date", "boolean", "ip"] {
        for (parameter, value) in [
            ("boost", json!(2)),
            ("fielddata", json!(true)),
            ("index_options", json!("docs")),
            ("index_phrases", json!(true)),
            ("index_prefixes", json!({})),
            ("norms", json!(false)),
            ("similarity", json!("boolean")),
            ("term_vector", json!("yes")),
        ] {
            let answer = mapped(kind, &json!({ parameter: value })).await;
            seen.insert(format!("{kind} {parameter}"), answer);
        }
    }
    assert_json_snapshot!(seen);
}

/// Parameters that need others.
#[tokio::test]
async fn together() {
    let mut seen = Vec::new();
    for parameters in [
        json!({"index": false, "index_options": "docs", "term_vector": "yes", "similarity": "boolean", "norms": false}),
        json!({"index": false, "index_phrases": true}),
        json!({"index": false, "index_prefixes": {}}),
        json!({"index": false, "fielddata": true}),
        json!({"index_options": "docs", "index_phrases": true}),
        json!({"index_options": "freqs", "index_phrases": true}),
        json!({"index_options": "docs", "position_increment_gap": 5}),
        json!({"index_options": "docs", "index_prefixes": {}, "fielddata": true}),
        json!({"index_options": "offsets", "position_increment_gap": 5, "index_phrases": true}),
    ] {
        let answer = mapped("text", &parameters).await;
        seen.push(json!({"parameters": parameters, "answer": answer}));
    }
    assert_json_snapshot!(seen);
}

/// What an update says of a field that has `before`.
#[tokio::test]
async fn updates() {
    let every = json!({
        "index_options": "offsets", "index_phrases": true, "index_prefixes": {}, "term_vector": "yes",
        "similarity": "boolean", "norms": false, "analyzer": "simple", "position_increment_gap": 3, "store": true,
        "boost": 2, "fielddata": true,
    });
    let mut seen = Vec::new();
    for (kind, before, after) in [
        ("text", every.clone(), json!({})),
        ("text", json!({}), every.clone()),
        ("text", every.clone(), every),
        ("text", json!({"norms": true}), json!({"norms": false})),
        ("text", json!({"boost": 2, "fielddata": true}), json!({})),
        ("text", json!({}), json!({"boost": 3, "fielddata": true})),
        (
            "text",
            json!({"index": false, "index_options": "docs"}),
            json!({}),
        ),
        ("text", json!({}), json!({"similarity": "BM25"})),
        (
            "match_only_text",
            json!({"term_vector": "yes", "similarity": "boolean"}),
            json!({}),
        ),
        ("keyword", json!({"norms": true}), json!({})),
        ("keyword", json!({}), json!({"norms": true})),
        (
            "keyword",
            json!({"similarity": "boolean", "store": true}),
            json!({}),
        ),
        ("keyword", json!({"boost": 2}), json!({"boost": 3})),
        ("long", json!({"store": true}), json!({})),
    ] {
        let index = unique_name("word-parameters");
        let body = json!({"mappings": {"properties": {"f": field(kind, &before)}}});
        assert_eq!(put_index(&index, Some(&body)).await.status(), 200);
        let update = json!({"properties": {"f": field(kind, &after)}}).to_string();
        let (status, answer) = call("PUT", &format!("/{index}/_mapping"), Some(&update)).await;
        let refused = (status != StatusCode::OK).then(|| answer["error"]["reason"].clone());
        let shown = shown(&index).await;
        seen.push(json!({"type": kind, "before": before, "after": after, "refused": refused, "shown": shown}));
    }
    assert_json_snapshot!(seen);
}
