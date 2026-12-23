//! `match_only_text` fields, whose words score 1, as OpenSearch 3.10.1 answers them (ADR 0196).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/match-only-text/>

use insta::{assert_json_snapshot, with_settings};
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const TYPE: &str = "match_only_text";

async fn index() -> String {
    let name = unique_name("match-only-text");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "m": {"type": TYPE, "fields": {"k": {"type": "keyword"}}},
        "t": {"type": "text", "fields": {"m": {"type": TYPE}}},
        "e": {"type": TYPE, "analyzer": "english"},
        "n": {"type": TYPE, "index": false},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut lines = String::new();
    for (id, text) in [
        json!("quick brown fox"),
        json!("the quick quick dog"),
        json!("brown quick fox jumps"),
        json!("fox"),
        json!(["quick", "brown"]),
        json!("Foxes jumping over lazy dogs and brown foxes"),
        json!(5),
    ]
    .iter()
    .enumerate()
    {
        let action = json!({"index": {"_id": id.to_string()}});
        let source = json!({"m": text, "t": text, "e": text, "n": text});
        lines.push_str(&[action.to_string(), source.to_string(), String::new()].join("\n"));
    }
    let written = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

/// The hits of `body` in the order of their scores and ids, or the shard's error.
async fn search(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search?_source=false");
    let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
    let Some(hits) = answer["hits"]["hits"].as_array() else {
        let cause = &answer["error"]["root_cause"][0];
        return json!([cause["type"], cause["reason"]]);
    };
    hits.iter()
        .map(|hit| json!([hit["_id"], hit["_score"], hit["fields"], hit["highlight"]]))
        .collect()
}

#[rstest]
#[case::plain("m")]
#[case::multi_field("t.m")]
#[case::analyzed("e")]
#[tokio::test]
async fn words_score_one_each(#[case] field: &str) {
    let name = index().await;
    let mut shown = Vec::new();
    for query in [
        json!({"match": {field: "quick"}}),
        json!({"match": {field: {"query": "quick quick fox", "boost": 2}}}),
        json!({"match": {field: {"query": "quick fox", "operator": "and"}}}),
        json!({"match": {field: {"query": "quick brown fox", "minimum_should_match": 2}}}),
        json!({"match": {field: {"query": "the", "analyzer": "stop", "zero_terms_query": "all"}}}),
        json!({"match_phrase": {field: "quick brown"}}),
        json!({"match_phrase": {field: {"query": "quick fox", "slop": 2, "boost": 3}}}),
        json!({"match_phrase": {field: {"query": "fox", "boost": 3}}}),
        json!({"match_phrase_prefix": {field: "quick bro"}}),
        json!({"match_phrase_prefix": {field: {"query": "bro", "boost": 2}}}),
        json!({"match_bool_prefix": {field: "quick bro"}}),
        json!({"term": {field: {"value": "fox", "boost": 4}}}),
        json!({"term": {field: {"value": "FOX", "case_insensitive": true}}}),
        json!({"terms": {field: ["fox", "dog"]}}),
        json!({"wildcard": {field: "f*x"}}),
        json!({"range": {field: {"gte": "f", "lt": "g"}}}),
        json!({"exists": {"field": field}}),
        json!({"query_string": {"query": format!("{field}:quick {field}:\"brown fox\" {field}:fo*")}}),
        json!({"simple_query_string": {"query": "\"quick brown\" +fox", "fields": [field]}}),
        json!({"multi_match": {"query": "quick fox", "fields": [format!("{field}^3"), "t"]}}),
        json!({"multi_match": {"query": "quick fox", "fields": [field, "t"], "type": "cross_fields"}}),
        json!({"multi_match": {"query": "quick fox", "fields": [field, "t"], "type": "most_fields"}}),
        json!({"multi_match": {"query": "quick bro", "fields": [field, "t"], "type": "bool_prefix"}}),
        json!({"bool": {"should": [{"match": {field: "quick brown"}}, {"match": {"t": "fox"}}]}}),
    ] {
        shown.push(json!([
            query,
            search(&name, &json!({"query": query})).await
        ]));
    }
    with_settings!({snapshot_suffix => field}, { assert_json_snapshot!(shown); });
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn it_is_shown_and_refused_as_text_is() {
    let name = index().await;
    let mut shown = Vec::new();
    let query = json!({"match": {"m": "quick fox"}});
    for body in [
        json!({"query": query, "highlight": {"fields": {"m": {}}}}),
        json!({"query": {"match_phrase": {"m": "quick brown"}}, "highlight": {"fields": {"m": {}}}}),
        json!({"query": query, "fields": ["m", "m.k"]}),
        json!({"sort": ["m"]}),
        json!({"docvalue_fields": ["m"]}),
        json!({"collapse": {"field": "m"}}),
        json!({"aggs": {"a": {"terms": {"field": "m"}}}}),
        json!({"query": {"match": {"n": "quick"}}}),
        json!({"query": {"exists": {"field": "n"}}}),
    ] {
        shown.push(search(&name, &body).await);
    }
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=m,t.m,n"), None).await;
    shown.push(caps["fields"].clone());
    for query in [query, json!({"term": {"m": "fox"}})] {
        let path = format!("/{name}/_validate/query?explain=true");
        let body = json!({"query": query}).to_string();
        let valid = ok("POST", &path, Some(&body)).await;
        shown.push(valid["explanations"][0]["explanation"].clone());
    }
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    shown.push(mapping[&name].clone());
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn mappings_refuse_what_the_type_leaves_out() {
    let name = index().await;
    let mut shown = Vec::new();
    let of = |param: &str, value: Value| json!({"x": {"type": TYPE, param: value}});
    for field in [
        of("norms", json!(true)),
        of("index_options", json!("positions")),
        of("index_phrases", json!(true)),
        of("index_prefixes", json!({})),
        of("ignore_above", json!(3)),
        of("analyzer", Value::Null),
        json!({"m": {"type": "text"}}),
        json!({"t": {"type": TYPE}}),
        json!({"e": {"type": TYPE}}),
        json!({"x": {"type": TYPE, "norms": false, "index_options": "docs", "index_phrases": false, "index_prefixes": null, "position_increment_gap": 5}}),
    ] {
        let body = json!({"properties": field}).to_string();
        let (_, answer) = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        let cause = &answer["error"]["root_cause"][0];
        shown.push(json!([field, cause["type"], cause["reason"]]));
    }
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    shown.push(mapping[&name]["mappings"]["properties"]["x"].clone());
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}
