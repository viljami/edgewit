//! The index settings that say how an index is asked when a search does not: whether a query may name a field that is
//! not there, what a `query_string` does with a value that a field cannot hold, how deep `nested` queries go, and how
//! many tokens `_analyze` makes.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    refused_definitions::told,
};

/// Edgewit's own tests hold its searches against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/search/tests/query_settings.json");

#[tokio::test]
async fn searches_go_by_the_settings() {
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    let groups: Vec<Map<String, Value>> = serde_json::from_value(list["groups"].take()).unwrap();
    let mut others = Vec::new();
    for mut group in groups {
        let settings = &group["settings"].take();
        // A body, and what it finds or its error.
        let searches: Vec<[String; 2]> = serde_json::from_value(group["searches"].take()).unwrap();
        let name = index(settings, &list["mappings"]).await;
        let path = format!("/{name}/_doc/1?refresh=true");
        call("PUT", &path, Some(&list["document"].to_string())).await;
        for [body, expected] in &searches {
            let (_, answer) = call("POST", &format!("/{name}/_search"), Some(body)).await;
            let said = match answer.get("error") {
                Some(error) => told(&error["failed_shards"][0]["reason"]),
                None => format!("finds {}", answer["hits"]["total"]["value"]),
            };
            if said != *expected {
                others.push(format!("{settings} {body}\n  {expected}\n  {said}"));
            }
        }
        delete_index_quietly(&name).await;
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

async fn index(settings: &Value, mappings: &Value) -> String {
    let name = unique_name("query-settings");
    put_index(
        &name,
        Some(&json!({"settings": settings, "mappings": mappings})),
    )
    .await;
    name
}

#[rstest]
#[case::as_many("as_many", json!({"text": "a b c"}))]
#[case::one_more("one_more", json!({"text": "a b c d"}))]
#[case::together("together", json!({"text": ["a b", "c d"]}))]
#[case::left_after_filters("left_after_filters", json!({"text": "a b c d", "tokenizer": "whitespace", "filter": ["stop"]}))]
#[case::made_before_filters(
    "made_before_filters",
    json!({"text": "a b c d", "tokenizer": "whitespace", "filter": ["stop"], "explain": true})
)]
#[tokio::test]
async fn so_many_tokens(#[case] case: &str, #[case] asked: Value) {
    let name = index(&json!({"index.analyze.max_token_count": 3}), &json!({})).await;
    let (status, answer) = call(
        "POST",
        &format!("/{name}/_analyze"),
        Some(&asked.to_string()),
    )
    .await;
    delete_index_quietly(&name).await;
    let said = answer.get("error").map(told).unwrap_or_default();
    insta::assert_snapshot!(format!("so_many_tokens@{case}"), format!("{status} {said}"));
}

/// A write that does not say how many copies it waits for waits for as many as its index says.
#[rstest]
#[case::the_settings("", 503)]
#[case::its_own("&wait_for_active_shards=1", 201)]
#[tokio::test]
async fn writes_wait_for_the_copies_of_the_setting(#[case] own: &str, #[case] expected: u16) {
    let name = index(&json!({"number_of_replicas": 1}), &json!({})).await;
    let setting = json!({"index.write.wait_for_active_shards": "all"}).to_string();
    ok("PUT", &format!("/{name}/_settings"), Some(&setting)).await;
    let path = format!("/{name}/_doc/2?timeout=100ms{own}");
    let (status, answer) = call("PUT", &path, Some("{}")).await;
    delete_index_quietly(&name).await;
    assert_eq!(status, expected, "{answer}");
}

#[tokio::test]
async fn no_more_copies_than_there_are() {
    let name = index(&json!({"number_of_replicas": 0}), &json!({})).await;
    let setting = json!({"index.write.wait_for_active_shards": 2});
    let path = format!("/{name}/_settings");
    let (_, update) = call("PUT", &path, Some(&setting.to_string())).await;
    let other = format!("/{name}-other");
    let body =
        json!({"settings": {"number_of_replicas": 0, "index.write.wait_for_active_shards": 2}});
    let (_, creation) = call("PUT", &other, Some(&body.to_string())).await;
    delete_index_quietly(&name).await;
    let shown = [&update, &creation].map(|answer| told(&answer["error"]));
    insta::assert_snapshot!("no_more_copies_than_there_are", shown.join("\n"));
}
