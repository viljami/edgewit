//! `wildcard` fields as OpenSearch 3.10.1 answers them (ADR 0197).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/wildcard/>
//!
//! What OpenSearch refuses or gets wrong for this type, such as ranges, fuzzy queries and `cardinality`, is in the tests
//! of `edgewit-core`.

use insta::{assert_json_snapshot, with_settings};
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const TYPE: &str = "wildcard";

fn settings() -> Value {
    json!({"number_of_shards": 1,
        "analysis": {"normalizer": {"low": {"type": "custom", "filter": ["lowercase"]}}}})
}

async fn index() -> String {
    let name = unique_name("wildcard");
    let body = json!({"settings": settings(), "mappings": {"properties": {
        "w": {"type": TYPE},
        "bare": {"type": TYPE, "doc_values": false},
        "low": {"type": TYPE, "normalizer": "low"},
        "short": {"type": TYPE, "ignore_above": 5},
        "t": {"type": "text", "fields": {"w": {"type": TYPE}}},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut lines = String::new();
    for (id, value) in [
        json!("quick brown fox"),
        json!("Quick"),
        json!(["a", "b", "a"]),
        json!(5),
        json!(true),
        json!(null),
        json!("a*b"),
        json!("a\\b"),
        json!("ab"),
        json!("abc"),
        json!("/var/log/x.log"),
        json!("äö"),
    ]
    .iter()
    .enumerate()
    {
        let action = json!({"index": {"_id": format!("{id:02}")}});
        let source = json!({"w": value, "bare": value, "low": value, "short": value, "t": value});
        lines.push_str(&[action.to_string(), source.to_string(), String::new()].join("\n"));
    }
    let written = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

/// The ids and scores of the hits of `query`, in the order of the ids, or its error.
async fn search(index: &str, query: &Value) -> Value {
    let path = format!("/{index}/_search?_source=false&size=20");
    let body = json!({ "query": query }).to_string();
    let (_, answer) = call("POST", &path, Some(&body)).await;
    let Some(hits) = answer["hits"]["hits"].as_array() else {
        let cause = &answer["error"]["root_cause"][0];
        return json!([cause["type"], cause["reason"]]);
    };
    let mut shown: Vec<String> = hits
        .iter()
        .map(|hit| format!("{} {}", hit["_id"], hit["_score"]).replace('"', ""))
        .collect();
    shown.sort_unstable();
    json!(shown)
}

#[rstest]
#[case::plain("w")]
#[case::without_doc_values("bare")]
#[case::normalized("low")]
#[case::ignore_above("short")]
#[case::multi_field("t.w")]
#[tokio::test]
async fn patterns_match_whole_values(#[case] field: &str) {
    let name = index().await;
    let mut shown = Vec::new();
    for query in [
        json!({"wildcard": {field: "*b*"}}),
        json!({"wildcard": {field: "q*x"}}),
        json!({"wildcard": {field: "a\\*b"}}),
        json!({"wildcard": {field: "a\\\\b"}}),
        json!({"wildcard": {field: "?b"}}),
        json!({"wildcard": {field: {"value": "*BROWN*", "case_insensitive": true}}}),
        json!({"wildcard": {field: {"value": "*log*", "boost": 2}}}),
        json!({"wildcard": {field: "*?ö"}}),
        json!({"regexp": {field: "q.*x"}}),
        json!({"regexp": {field: "[ab]+c?"}}),
        json!({"regexp": {field: {"value": "Q.*", "case_insensitive": true}}}),
        json!({"regexp": {field: "/var/.*"}}),
        json!({"regexp": {field: "a|ab"}}),
        json!({"regexp": {field: "(.*)og"}}),
        json!({"prefix": {field: "qu"}}),
        json!({"prefix": {field: {"value": "QU", "case_insensitive": true}}}),
        json!({"prefix": {field: {"value": "qu", "boost": 2}}}),
        json!({"query_string": {"query": format!("{field}:qu*")}}),
        json!({"query_string": {"query": format!("{field}:*b*")}}),
    ] {
        shown.push(json!([query, search(&name, &query).await]));
    }
    with_settings!({snapshot_suffix => field.replace('.', "-")}, {
        assert_json_snapshot!("patterns_match_whole_values", shown);
    });
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::plain("w")]
#[case::without_doc_values("bare")]
#[case::normalized("low")]
#[case::ignore_above("short")]
#[case::multi_field("t.w")]
#[tokio::test]
async fn terms_match_whole_values(#[case] field: &str) {
    let name = index().await;
    let mut shown = Vec::new();
    for query in [
        json!({"term": {field: "quick brown fox"}}),
        json!({"term": {field: "Quick"}}),
        json!({"term": {field: "QUICK"}}),
        json!({"term": {field: {"value": "Quick", "boost": 3}}}),
        json!({"term": {field: {"value": "QUICK", "case_insensitive": true}}}),
        json!({"term": {field: 5}}),
        json!({"term": {field: true}}),
        json!({"term": {field: "a*b"}}),
        json!({"terms": {field: ["ab", "abc"]}}),
        json!({"terms": {field: ["ab", "abc"], "boost": 2}}),
        json!({"match": {field: "quick brown fox"}}),
        json!({"match": {field: "ab abc"}}),
        json!({"match_phrase": {field: "quick brown fox"}}),
        json!({"exists": {"field": field}}),
    ] {
        shown.push(json!([query, search(&name, &query).await]));
    }
    with_settings!({snapshot_suffix => field.replace('.', "-")}, {
        assert_json_snapshot!("terms_match_whole_values", shown);
    });
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn doc_values_show_and_sort() {
    let name = index().await;
    let mut shown = Vec::new();
    for body in [
        json!({"sort": ["w"], "docvalue_fields": ["w", "low", "short", "t.w"]}),
        json!({"sort": ["bare"]}),
        json!({"docvalue_fields": ["bare"]}),
        json!({"size": 0, "aggs": {"x": {"value_count": {"field": "w"}}}}),
        json!({"size": 0, "aggs": {"x": {"missing": {"field": "short"}}}}),
        json!({"size": 0, "aggs": {"x": {"terms": {"field": "bare"}}}}),
    ] {
        let path = format!("/{name}/_search?_source=false");
        let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
        let hits = answer["hits"]["hits"].as_array().map_or(0, Vec::len);
        let hits: Vec<Value> = (0..hits)
            .map(|at| &answer["hits"]["hits"][at])
            .map(|hit| json!([hit["_id"], hit["sort"], hit["fields"]]))
            .collect();
        let cause = &answer["error"]["root_cause"][0]["reason"];
        shown.push(json!([body, hits, answer["aggregations"], cause]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn mappings_show_doc_values() {
    let mut shown = Vec::new();
    for params in [
        json!({}),
        json!({"doc_values": true}),
        json!({"doc_values": false}),
        json!({"ignore_above": 3}),
        json!({"normalizer": "low"}),
        json!({"index": false}),
        json!({"store": true}),
        json!({"norms": true}),
        json!({"split_queries_on_whitespace": true}),
        json!({"foo": 1}),
    ] {
        let name = unique_name("wildcard");
        let mut field = json!({ "type": TYPE });
        if let (Some(field), Some(params)) = (field.as_object_mut(), params.as_object()) {
            field.extend(params.clone());
        }
        let body = json!({"settings": settings(), "mappings": {"properties": {"w": field}}});
        let (status, answer) = call("PUT", &format!("/{name}"), Some(&body.to_string())).await;
        shown.push(if status == StatusCode::OK {
            let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
            json!([params, mapping[&name]["mappings"]])
        } else {
            json!([params, answer["error"]["reason"]])
        });
        delete_index_quietly(&name).await;
    }
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn updates_change_only_ignore_above() {
    let name = index().await;
    let mut shown = Vec::new();
    for properties in [
        json!({"w": {"type": TYPE}}),
        json!({"w": {"type": "keyword"}}),
        json!({"w": {"type": TYPE, "doc_values": false}}),
        json!({"w": {"type": TYPE, "normalizer": "low"}}),
        json!({"short": {"type": TYPE, "ignore_above": 9}}),
        json!({"short": {"type": TYPE}}),
        json!({"new": {"type": "keyword"}}),
        json!({"new": {"type": TYPE}}),
    ] {
        let body = json!({ "properties": properties }).to_string();
        let (_, answer) = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        let error = &answer["error"];
        shown.push(json!([
            properties,
            answer["acknowledged"],
            error["type"],
            error["reason"]
        ]));
    }
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    shown.push(mapping[&name]["mappings"]["properties"].clone());
    let path = format!("/{name}/_field_caps?fields=w,bare,t.w");
    shown.push(ok("GET", &path, None).await["fields"].clone());
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}
