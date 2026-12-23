//! Queries on `_routing`: each document's custom routing is a term, whole, without doc values.
//! <https://docs.opensearch.org/3.10/field-types/metadata-fields/routing/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of one shard: documents `1` to `4` routed to `a`, `ab`, `B 1` and `b`, and `5` without a routing.
async fn filled() -> String {
    let name = unique_name("routing-queries");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"text": {"type": "text"}}},
    });
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    let routings = [Some("a"), Some("ab"), Some("B 1"), Some("b"), None];
    let bulk = (1..)
        .zip(routings)
        .map(|(id, routing)| {
            let mut action = json!({"index": {"_index": name, "_id": id.to_string()}});
            if let Some(routing) = routing {
                action["index"]["routing"] = json!(routing);
            }
            format!("{action}\n{}\n", json!({"text": "one"}))
        })
        .collect::<Vec<_>>()
        .concat();
    let written = ok("POST", "/_bulk?refresh=true", Some(&bulk)).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

#[rstest]
#[case::term(json!({"term": {"_routing": "a"}}), json!(["1"]))]
#[case::term_in_any_case(json!({"term": {"_routing": {"value": "b 1", "case_insensitive": true}}}), json!(["3"]))]
#[case::terms(json!({"terms": {"_routing": ["a", "b", "c"]}}), json!(["1", "4"]))]
#[case::prefix(json!({"prefix": {"_routing": "a"}}), json!(["1", "2"]))]
#[case::wildcard(json!({"wildcard": {"_routing": "*b"}}), json!(["2", "4"]))]
#[case::regexp(json!({"regexp": {"_routing": "ab?"}}), json!(["1", "2"]))]
#[case::range(json!({"range": {"_routing": {"gt": "a"}}}), json!(["2", "4"]))]
#[case::exists(json!({"exists": {"field": "_routing"}}), json!(["1", "2", "3", "4"]))]
#[case::no_routing(json!({"bool": {"must_not": {"exists": {"field": "_routing"}}}}), json!(["5"]))]
#[case::a_match_is_not_analyzed(json!({"match": {"_routing": "B 1"}}), json!(["3"]))]
#[case::bool_prefix_matches_whole(json!({"match_bool_prefix": {"_routing": "a"}}), json!(["1"]))]
#[case::multi_match(json!({"multi_match": {"query": "a", "fields": ["_routing"]}}), json!(["1"]))]
#[case::multi_match_by_pattern(json!({"multi_match": {"query": "a", "fields": ["_rout*"]}}), json!(["1"]))]
#[case::every_field_leaves_it_out(json!({"multi_match": {"query": "a", "fields": ["*"]}}), json!([]))]
#[case::query_string(json!({"query_string": {"query": "_routing:a*"}}), json!(["1", "2"]))]
#[case::constant_score(json!({"constant_score": {"filter": {"term": {"_routing": "ab"}}}}), json!(["2"]))]
#[tokio::test]
async fn a_query_finds_documents_by_routing(#[case] query: Value, #[case] ids: Value) {
    let name = filled().await;
    let body = json!({"query": query}).to_string();
    let found = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
    delete_index_quietly(&name).await;
    let hits = found["hits"]["hits"].as_array().expect("hits").iter();
    let mut read: Vec<&str> = hits.filter_map(|hit| hit["_id"].as_str()).collect();
    read.sort_unstable();
    assert_eq!(json!(read), ids);
}

const FIELDDATA: &str = "Fielddata is not supported on field [_routing] of type [_routing]";

#[rstest]
#[case::sort(json!({"sort": ["_routing"]}), FIELDDATA)]
#[case::aggregation(json!({"aggs": {"by": {"terms": {"field": "_routing"}}}}), FIELDDATA)]
#[case::docvalue_fields(json!({"docvalue_fields": ["_routing"]}), FIELDDATA)]
#[case::collapse(
    json!({"collapse": {"field": "_routing"}}),
    "unknown type for collapse field `_routing`, only keywords and numbers are accepted"
)]
#[case::phrase_prefix(
    json!({"query": {"match_phrase_prefix": {"_routing": "a"}}}),
    "failed to create query: Can only use phrase prefix queries on text fields - not on [_routing] which is of type [_routing]"
)]
#[tokio::test]
async fn what_needs_doc_values_is_refused(#[case] body: Value, #[case] reason: &str) {
    let name = filled().await;
    let path = format!("/{name}/_search");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    delete_index_quietly(&name).await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(
        answer["error"]["root_cause"][0]["reason"], reason,
        "{answer}"
    );
}

/// A query on `_routing` picks what a delete by query takes away.
#[tokio::test]
async fn a_delete_by_query_takes_a_routing_away() {
    let name = filled().await;
    let query = r#"{"query":{"term":{"_routing":"ab"}}}"#;
    let path = format!("/{name}/_delete_by_query?refresh=true");
    let deleted = ok("POST", &path, Some(query)).await;
    let left = ok("GET", &format!("/{name}/_count"), None).await;
    delete_index_quietly(&name).await;
    assert_eq!(deleted["deleted"], 1, "{deleted}");
    assert_eq!(left["count"], 4, "{left}");
}
