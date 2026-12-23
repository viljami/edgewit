//! Suggestions beside the rest of a search: its hits, its aggregations, its pages.

use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use super::index;
use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// A search body that asks for a suggestion, with what else `rest` has.
fn body(rest: &Value) -> Value {
    let mut body = json!({"suggest": {"s": {"text": "nobl", "term": {"field": "t"}}}});
    for (name, value) in rest.as_object().into_iter().flatten() {
        body[name] = value.clone();
    }
    body
}

/// An answer without what changes from run to run, and only the ids and scores of its hits.
fn stable(mut answer: Value) -> Value {
    let fields = answer.as_object_mut().unwrap();
    for name in ["took", "_shards", "_scroll_id"] {
        fields.remove(name);
    }
    for hit in answer["hits"]["hits"].as_array_mut().into_iter().flatten() {
        *hit = json!([hit["_id"], hit["_score"]]);
    }
    answer
}

#[tokio::test]
async fn without_a_query_or_aggregations_there_are_no_hits() {
    let index = index(1).await;
    let prize = json!({"match": {"t": "prize"}});
    let highest = json!({"n": {"max": {"field": "n"}}});
    let collapse = json!({"query": prize, "collapse": {"field": "k"}, "size": 2});
    let mut shown = Map::new();
    for (name, path, body) in [
        ("alone", "_search", body(&json!({}))),
        (
            "with a size",
            "_search",
            body(&json!({"size": 3, "sort": ["n"]})),
        ),
        (
            "with a filter",
            "_search",
            body(&json!({"post_filter": prize})),
        ),
        (
            "without a total",
            "_search",
            body(&json!({"track_total_hits": false})),
        ),
        (
            "with a query",
            "_search",
            body(&json!({"query": prize, "size": 1})),
        ),
        (
            "with no hits asked for",
            "_search",
            body(&json!({"query": prize, "size": 0})),
        ),
        (
            "with aggregations",
            "_search",
            body(&json!({"aggs": highest, "size": 1})),
        ),
        ("with collapsed hits", "_search", body(&collapse)),
        (
            "with a query in the URL",
            "_search?q=t:prize&size=1",
            body(&json!({})),
        ),
        ("no suggestions", "_search", json!({"suggest": {}})),
        (
            "no suggestions, with a query",
            "_search",
            json!({"suggest": {}, "query": prize, "size": 1}),
        ),
    ] {
        let path = format!("/{index}/{path}");
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        assert_eq!(status, StatusCode::OK, "{name}: {answer}");
        shown.insert(name.to_owned(), stable(answer));
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(Value::Object(shown));
}

#[tokio::test]
async fn every_page_of_a_scroll_has_the_suggestions() {
    let index = index(2).await;
    let first = body(&json!({"query": {"match": {"t": "prize"}}, "size": 3, "sort": ["n"]}));
    let path = format!("/{index}/_search?scroll=1m");
    let (status, first) = call("POST", &path, Some(&first.to_string())).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let next = json!({"scroll_id": first["_scroll_id"], "scroll": "1m"}).to_string();
    let (status, second) = call("POST", "/_search/scroll", Some(&next)).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    delete_index_quietly(&index).await;
    assert!(second["suggest"]["s"].is_array(), "{second}");
    insta::assert_json_snapshot!([stable(first), stable(second)]);
}

#[tokio::test]
async fn searches_sent_together_have_their_own_suggestions() {
    let index = index(1).await;
    let (with, without) = (body(&json!({})), json!({"query": {"match": {"t": "fox"}}}));
    let lines = format!("{{}}\n{with}\n{{}}\n{without}\n");
    let (status, answer) = call("POST", &format!("/{index}/_msearch"), Some(&lines)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    delete_index_quietly(&index).await;
    let answers = answer["responses"].as_array().unwrap();
    let shown: Vec<Value> = answers.iter().cloned().map(stable).collect();
    insta::assert_json_snapshot!(shown);
}

/// The parts of a text go together over indices only when each index splits it in the same ones.
#[tokio::test]
async fn indices_that_split_a_text_in_different_ways() {
    let words = index(1).await;
    let letters = unique_name("suggested-letters");
    let text = json!({"type": "text", "analyzer": "simple"});
    let mappings = json!({"mappings": {"properties": {"t": text}}});
    let created = put_index(&letters, Some(&mappings)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let path = format!("/{words},{letters}/_search");
    let mut shown = Map::new();
    for text in ["nobl", "nobl 7", "7nobl"] {
        let body = json!({"suggest": {"s": {"text": text, "term": {"field": "t"}}}});
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        shown.insert(text.to_owned(), json!([status.as_u16(), stable(answer)]));
    }
    for index in [words, letters] {
        delete_index_quietly(&index).await;
    }
    insta::assert_json_snapshot!(Value::Object(shown));
}
