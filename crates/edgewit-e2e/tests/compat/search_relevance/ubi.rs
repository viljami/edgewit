//! User Behavior Insights: searches that are kept, samples of them, and judgments from clicks.

use std::time::{Duration, Instant};

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};
use tokio::time::sleep;

use super::{PATIENCE, asked, done, filled, put, shop, shown};
use crate::{
    call::{call, ok, refused},
    index::unique_name,
};

/// The search that was kept with the id `id`.
async fn kept(id: &str) -> Value {
    let search = json!({"query": {"term": {"query_id": id}}}).to_string();
    let end = Instant::now() + PATIENCE;
    loop {
        call("POST", "/ubi_queries/_refresh", None).await;
        let (_, found) = call("POST", "/ubi_queries/_search", Some(&search)).await;
        let document = &found["hits"]["hits"][0]["_source"];
        if document.is_object() {
            return document.clone();
        }
        assert!(Instant::now() < end, "the search [{id}] is not kept");
        sleep(Duration::from_millis(100)).await;
    }
}

async fn initialize() {
    let end = Instant::now() + PATIENCE;
    loop {
        let (status, answer) = call("POST", "/_plugins/ubi/initialize", None).await;
        if status == StatusCode::OK {
            assert_eq!(answer, json!({"message": "UBI indexes created."}));
            return;
        }
        assert!(Instant::now() < end, "{answer}");
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_search_is_kept_with_what_it_found() {
    initialize().await;
    let index = shop().await;
    let id = unique_name("query");
    let ubi = json!({
        "query_id": id, "user_query": "a hat", "client_id": "c", "application": "app", "object_id_field": "brand",
        "query_attributes": {"a": "x", "b": 1},
    });
    let search = json!({"query": {"match": {"name": "hat"}}, "ext": {"ubi": ubi}}).to_string();
    let found = ok("POST", &format!("/{index}/_search"), Some(&search)).await;
    assert_eq!(found["ext"], json!({"ubi": {"query_id": id}}));
    let mut document = kept(&id).await;
    // It is the search as each server writes it.
    assert!(document["query"].take().is_string());
    assert_json_snapshot!(
        "a_search_is_kept_with_what_it_found",
        shown(&document, &[(&id, "its id")])
    );
}

#[tokio::test]
async fn a_search_that_says_nothing_gets_an_id() {
    initialize().await;
    let index = shop().await;
    let search = json!({"query": {"match": {"name": "hat"}}, "size": 1, "ext": {"ubi": {}}});
    let found = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(&search.to_string()),
    )
    .await;
    let id = found["ext"]["ubi"]["query_id"].as_str().expect("an id");
    let mut document = kept(id).await;
    assert!(document["query"].take().is_string());
    // OpenSearch writes Lucene's own number of the document here, which says nothing to anybody.
    let ids = document["query_response_hit_ids"].take();
    assert_eq!(ids.as_array().map(Vec::len), Some(1));
    assert_json_snapshot!(
        "a_search_that_says_nothing_gets_an_id",
        shown(&document, &[])
    );
}

#[tokio::test]
async fn a_search_of_many_is_kept_too() {
    initialize().await;
    let index = shop().await;
    let id = unique_name("query");
    let ubi = json!({"query_id": id, "object_id_field": "name"});
    let search = json!({"query": {"match_all": {}}, "size": 2, "ext": {"ubi": ubi}});
    let lines = format!("{{}}\n{search}\n");
    let found = ok("POST", &format!("/{index}/_msearch"), Some(&lines)).await;
    assert_eq!(found["responses"][0]["ext"], Value::Null);
    assert_eq!(
        kept(&id).await["query_response_hit_ids"],
        json!(["red shoe", "blue shoe"])
    );
}

#[rstest]
#[case::a_number(json!({"query_id": 5}), "[1:27] [ubi] query_id doesn't support values of type: VALUE_NUMBER")]
#[case::another_part(json!({"zz": 1}), "[1:16] [ubi] unknown field [zz]")]
#[case::an_attribute_without_text(
    json!({"query_attributes": {"a": null}}), "[1:40] [ubi] failed to parse field [query_attributes]"
)]
#[tokio::test]
async fn what_a_search_cannot_say(#[case] ubi: Value, #[case] reason: &str) {
    let search = json!({"ext": {"ubi": ubi}}).to_string();
    assert_eq!(
        refused("POST", "/_search", Some(&search)).await,
        (
            400,
            "x_content_parse_exception".to_owned(),
            reason.to_owned()
        )
    );
}

/// An index of searches: `often` three times, `twice` two times, `once`, and one without words.
async fn searched() -> String {
    let queries = ["often", "twice", "often", "once", "", "often", "twice"];
    let documents = queries.map(|query| json!({"user_query": query}));
    let properties = json!({"user_query": {"type": "keyword"}});
    filled("srw-queries", &properties, &documents).await
}

#[rstest]
#[case::the_most_common(json!({"sampling": "topn", "querySetSize": 2}), &["often", "twice"])]
#[case::all(json!({"sampling": "random"}), &["often", "once", "twice"])]
#[case::all_by_how_often(json!({}), &["often", "once", "twice"])]
#[tokio::test]
async fn a_query_set_is_a_sample_of_the_searches(#[case] how: Value, #[case] queries: &[&str]) {
    let mut set = how;
    set["name"] = json!("sample");
    set["ubiQueriesIndex"] = json!(searched().await);
    let id = put("POST", "/query_sets", &set, "query_set_id").await;
    let set = done(&format!("/query_sets/{id}")).await;
    let found = set["querySetQueries"].as_array().expect("queries");
    let mut found: Vec<&str> = found
        .iter()
        .filter_map(|query| query["queryText"].as_str())
        .collect();
    // The default way of OpenSearch also picks searches without words.
    found.retain(|query| !query.is_empty());
    found.sort_unstable();
    assert_eq!(found, queries);
}

#[tokio::test]
async fn samples_that_cannot_be_taken() {
    let index = searched().await;
    let refused = async |set: Value| {
        let (status, answer) = asked("POST", "/query_sets", Some(&set)).await;
        let reason = answer
            .as_str()
            .map_or_else(|| answer["error"]["reason"].clone(), |text| json!(text));
        (status.as_u16(), reason)
    };
    assert_eq!(
        refused(json!({"name": "a", "ubiQueriesIndex": "nope"})).await,
        (409, json!("UBI queries index does not exist"))
    );
    assert_eq!(
        refused(json!({"name": "a", "ubiQueriesIndex": index, "sampling": "zz"})).await,
        (400, json!("Unknown sampler type: zz"))
    );
    assert_eq!(
        refused(json!({"name": "a", "ubiQueriesIndex": index, "querySetSize": 1001})).await,
        (403, json!("Query Set Limit Exceeded."))
    );
}

/// An index of events: who saw and clicked what for `hat`.
async fn clicked() -> String {
    let event = |action: &str, id: &str, place: u32, day: &str| {
        json!({
            "query_id": "q", "action_name": action, "user_query": "hat", "timestamp": format!("{day}T10:00:00.000Z"),
            "event_attributes": {"object": {"object_id": id}, "position": {"ordinal": place}},
        })
    };
    let mut events = Vec::new();
    for (id, place, seen, clicks) in [
        ("1", 1, 4, 2),
        ("2", 2, 4, 1),
        ("3", 1, 2, 2),
        ("4", 9, 2, 1),
    ] {
        for _ in 0..seen {
            events.push(event("impression", id, place, "2026-01-02"));
        }
        for _ in 0..clicks {
            events.push(event("click", id, place, "2026-01-02"));
        }
    }
    events.push(event("click", "2", 2, "2026-02-02"));
    let word = json!({"type": "keyword"});
    let properties = json!({
        "query_id": word, "action_name": word, "user_query": word,
        "timestamp": {"type": "date", "format": "strict_date_time"},
        "event_attributes": {"properties": {
            "object": {"properties": {"object_id": word}},
            "position": {"properties": {"ordinal": {"type": "integer"}}},
        }},
    });
    filled("srw-events", &properties, &events).await
}

#[rstest]
#[case::of_all(json!({"maxRank": 20}))]
#[case::down_to_a_place(json!({"maxRank": 3}))]
#[case::until_a_day(json!({"maxRank": 20, "startDate": "2026-01-01", "endDate": "2026-01-31"}))]
#[tokio::test]
async fn clicks_say_how_relevant_documents_are(#[case] asked: Value) {
    let index = clicked().await;
    let mut judgment = asked;
    judgment["name"] = json!("clicks");
    judgment["type"] = json!("UBI_JUDGMENT");
    judgment["clickModel"] = json!("coec");
    judgment["ubiEventsIndex"] = json!(index);
    let id = put("PUT", "/judgments", &judgment, "judgment_id").await;
    let mut document = done(&format!("/judgments/{id}")).await;
    let ratings = document["judgmentRatings"][0]["ratings"]
        .as_array_mut()
        .expect("ratings");
    ratings.sort_by_key(|rating| rating["docId"].to_string());
    let name = std::thread::current().name().unwrap_or_default().to_owned();
    let case = name.rsplit("::").next().unwrap_or_default().to_owned();
    insta::with_settings!({snapshot_suffix => case}, {
        let shown = shown(&document, &[(&id, "its id"), (&index, "the events")]);
        assert_json_snapshot!("clicks_say_how_relevant_documents_are", shown);
    });
}

#[tokio::test]
async fn a_click_model_that_there_is_not() {
    let judgment = json!({
        "name": "a", "type": "UBI_JUDGMENT", "clickModel": "zz", "maxRank": 3, "ubiEventsIndex": clicked().await,
    });
    let id = put("PUT", "/judgments", &judgment, "judgment_id").await;
    let judgment = done(&format!("/judgments/{id}")).await;
    assert_eq!(
        (&judgment["status"], &judgment["metadata"]["error"]),
        (&json!("ERROR"), &json!("Unsupported click model: zz"))
    );
}
