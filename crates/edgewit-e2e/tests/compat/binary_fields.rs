//! `binary` fields, Base64 text that nothing searches, as OpenSearch 3.10.1 answers them (ADR 0195).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/binary/>

use insta::{assert_json_snapshot, with_settings};
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index with a `binary` field that is only kept, one with `store`, one with `doc_values` and one with both.
async fn index() -> String {
    let name = unique_name("binary-fields");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "kept": {"type": "binary"},
        "stored": {"type": "binary", "store": true},
        "listed": {"type": "binary", "doc_values": true},
        "both": {"type": "binary", "doc_values": true, "store": true, "index": false},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    name
}

/// What `answer` says without what differs from run to run: the type and reason of its error, or `shown` of it.
fn or_error(answer: &Value, shown: impl Fn(&Value) -> Value) -> Value {
    if answer.get("error").is_some() {
        let cause = &answer["error"]["root_cause"][0];
        return json!([cause["type"], cause["reason"]]);
    }
    shown(answer)
}

async fn search(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search?_source=false&size=20");
    let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
    or_error(&answer, |answer| {
        let hits = answer["hits"]["hits"].as_array().unwrap().iter();
        let mut hits: Vec<Value> = hits
            .map(|hit| json!([hit["_id"], hit["_score"], hit["fields"]]))
            .collect();
        hits.sort_by_key(ToString::to_string);
        json!({"hits": hits, "aggregations": answer["aggregations"]})
    })
}

#[tokio::test]
async fn mappings_show_what_is_not_the_default() {
    let name = index().await;
    let path = format!("/{name}/_mapping");
    let mut shown = vec![ok("GET", &path, None).await[&name].clone()];
    for field in [
        json!({"kept": {"type": "binary", "store": true}}),
        json!({"kept": {"type": "binary", "doc_values": true}}),
        json!({"listed": {"type": "binary"}}),
        json!({"kept": {"type": "keyword"}}),
        json!({"kept": {"type": "binary", "store": false, "doc_values": false}}),
        json!({"more": {"type": "binary", "null_value": "YQ=="}}),
        json!({"more": {"type": "binary", "ignore_malformed": true}}),
    ] {
        let body = json!({"properties": field}).to_string();
        let (_, answer) = call("PUT", &path, Some(&body)).await;
        shown.push(or_error(&answer, Value::clone));
    }
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=*e*,both"), None).await;
    for field in ["kept", "stored", "listed", "both"] {
        shown.push(caps["fields"][field].clone());
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

/// The statuses of a document with `value` in each of the four fields.
#[rstest]
#[case::text(json!("U29tZSBi"), [201; 4])]
#[case::groups_apart(json!("U29t\nZSBi"), [201; 4])]
#[case::spaces_around(json!(" YQ== "), [201; 4])]
#[case::two_texts(json!("YQ== Yg=="), [201; 4])]
#[case::bits_too_many(json!("YR=="), [201; 4])]
#[case::empty(json!(""), [201; 4])]
#[case::null(Value::Null, [201; 4])]
#[case::list(json!(["YQ==", ["Yg=="]]), [201; 4])]
#[case::no_padding(json!("YQ"), [201, 400, 400, 400])]
#[case::other_alphabet(json!("_-_-"), [201, 400, 400, 400])]
#[case::a_group_apart(json!("U2 9t"), [201, 400, 400, 400])]
#[case::number(json!(5), [201, 400, 400, 400])]
#[case::flag(json!(true), [201, 400, 400, 400])]
#[case::object(json!({"x": 1}), [400; 4])]
#[tokio::test]
async fn only_what_is_stored_or_listed_is_checked(
    #[case] value: Value,
    #[case] expected: [u16; 4],
) {
    let name = index().await;
    let mut statuses = Vec::new();
    for field in ["kept", "stored", "listed", "both"] {
        let body = json!({ field: value }).to_string();
        let (status, answer) = call("PUT", &format!("/{name}/_doc/{field}"), Some(&body)).await;
        if status == StatusCode::BAD_REQUEST {
            assert_eq!(answer["error"]["type"], "mapper_parsing_exception");
        }
        statuses.push(status.as_u16());
    }
    assert_eq!(statuses, expected);
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::kept("kept")]
#[case::stored("stored")]
#[case::listed("listed")]
#[tokio::test]
async fn searches_find_only_that_there_is_a_value(#[case] field: &str) {
    let name = index().await;
    for (id, value) in [
        ("1", json!("U29tZSBi")),
        ("2", json!(["+w==", "YQ==", "YQ=="])),
        ("3", Value::Null),
    ] {
        let body = json!({ field: value }).to_string();
        call(
            "PUT",
            &format!("/{name}/_doc/{id}?refresh=true"),
            Some(&body),
        )
        .await;
    }
    let mut shown = Vec::new();
    for query in [
        json!({"exists": {"field": field}}),
        json!({"term": {field: "YQ=="}}),
        json!({"terms": {field: ["YQ=="]}}),
        json!({"match": {field: "YQ=="}}),
        json!({"match_phrase": {field: "YQ=="}}),
        json!({"match_phrase_prefix": {field: "YQ=="}}),
        json!({"match_bool_prefix": {field: "YQ=="}}),
        json!({"multi_match": {"query": "YQ==", "fields": [field]}}),
        json!({"multi_match": {"query": "YQ==", "fields": ["*"]}}),
        json!({"query_string": {"query": "YQ"}}),
        json!({"range": {field: {"gte": "a"}}}),
        json!({"prefix": {field: "Y"}}),
        json!({"wildcard": {field: "Y*"}}),
        json!({"regexp": {field: "Y.*"}}),
        json!({"fuzzy": {field: "YQ"}}),
    ] {
        shown.push(json!([
            query,
            search(&name, &json!({"query": query})).await
        ]));
    }
    for body in [
        json!({"fields": [field]}),
        json!({"fields": [{"field": field, "format": "x"}]}),
        json!({"docvalue_fields": [field]}),
        json!({"docvalue_fields": [{"field": field, "format": "x"}]}),
        json!({"sort": [field]}),
        json!({"collapse": {"field": field}}),
        json!({"aggs": {"a": {"value_count": {"field": field}}}}),
        json!({"aggs": {"a": {"cardinality": {"field": field}}}}),
        json!({"aggs": {"a": {"missing": {"field": field}}}}),
        json!({"aggs": {"a": {"max": {"field": field}}}}),
    ] {
        shown.push(json!([body, search(&name, &body).await]));
    }
    with_settings!({snapshot_suffix => field}, { assert_json_snapshot!(shown); });
    delete_index_quietly(&name).await;
}
