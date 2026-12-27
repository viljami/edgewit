//! Searches that are kept.

use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};

use crate::setup::{API, App, app};

/// The searches that are kept, once there are `count`.
async fn kept(app: &App, count: usize) -> Vec<Value> {
    for _ in 0..200 {
        let _ = app.call("POST /ubi_queries/_refresh", None).await;
        let (_, found) = app.call("POST /ubi_queries/_search", None).await;
        let hits = found["hits"]["hits"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if hits.len() == count {
            return hits
                .into_iter()
                .map(|mut hit| hit["_source"].take())
                .collect();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("there are not {count} searches");
}

#[rstest]
#[tokio::test]
async fn the_index_is_made_by_the_first_search(#[future(awt)] app: App) {
    let search =
        json!({"query": {"match": {"name": "hat"}}, "ext": {"ubi": {"user_query": "hat"}}});
    app.ok("POST /shop/_search", Some(search)).await;
    assert_eq!(kept(&app, 1).await[0]["user_query"], "hat");
    let index = app.ok("GET /ubi_queries", None).await;
    let index = &index["ubi_queries"];
    assert_eq!(index["mappings"]["dynamic"], "false");
    assert_eq!(
        index["mappings"]["properties"]["user_query"]["type"],
        "keyword"
    );
    assert_eq!(index["settings"]["index"]["number_of_shards"], "1");
    // Both indices are there after this, however often it is asked.
    app.ok("POST /_plugins/ubi/initialize", None).await;
    app.ok("POST /_plugins/ubi/initialize", None).await;
    app.ok("GET /ubi_events", None).await;
}

#[rstest]
#[case::a_field(json!("name"), json!(["hat"]))]
#[case::a_field_that_is_not_there(json!("sku"), json!([null]))]
#[case::no_name(json!(""), json!(["1"]))]
#[tokio::test]
async fn the_field_that_names_the_objects(
    #[future(awt)] app: App,
    #[case] field: Value,
    #[case] ids: Value,
) {
    let search =
        json!({"query": {"match": {"name": "hat"}}, "ext": {"ubi": {"object_id_field": field}}});
    app.ok("POST /shop/_search", Some(search)).await;
    assert_eq!(kept(&app, 1).await[0]["query_response_hit_ids"], ids);
}

#[rstest]
#[tokio::test]
async fn what_was_searched_often_is_a_query_set(#[future(awt)] app: App) {
    for query in ["hat", "shoe", "hat"] {
        let search = json!({"ext": {"ubi": {"user_query": query}}});
        app.ok("POST /shop/_search", Some(search)).await;
    }
    kept(&app, 3).await;
    let sample = json!({"name": "often", "sampling": "topn", "querySetSize": 1});
    let made = app
        .ok(&format!("POST {API}/query_sets"), Some(sample))
        .await;
    let id = made["query_set_id"].as_str().expect("an id");
    let set = app.done(&format!("query_sets/{id}")).await;
    assert_eq!(
        (&set["querySetQueries"], &set["sampling"]),
        (
            &json!([{"queryText": "hat", "customFields": {}}]),
            &json!("topn")
        )
    );
}
