//! What people write: that it is kept, listed, found and deleted.

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{asked, configuration, done, put, shop, shown};

/// The document `id`, as it is found alone.
async fn one(path: &str, id: &str) -> Value {
    shown(
        &done(&format!("{path}/{id}")).await,
        &[(&id.to_owned(), "its id")],
    )
}

#[tokio::test]
async fn a_query_set_keeps_the_other_fields_as_text() {
    let set = json!({"name": "words", "description": "some", "sampling": "manual", "querySetQueries": [
        {"queryText": "red shoe"}, {"queryText": "blue ä", "referenceAnswer": "x", "n": 5, "empty": "", "none": null},
    ]});
    let id = put("PUT", "/query_sets", &set, "query_set_id").await;
    assert_json_snapshot!(
        "a_query_set_keeps_the_other_fields_as_text",
        one("/query_sets", &id).await
    );
}

#[tokio::test]
async fn a_search_configuration_is_kept_as_text() {
    let index = shop().await;
    let id = configuration(&index, "{}").await;
    let mut document = one("/search_configurations", &id).await;
    assert_eq!(document["index"].take(), json!(index));
    assert_json_snapshot!("a_search_configuration_is_kept_as_text", document);
}

fn judged(ratings: &Value) -> Value {
    json!({"name": "by hand", "type": "IMPORT_JUDGMENT", "judgmentRatings": ratings})
}

#[tokio::test]
async fn ratings_are_kept_as_they_were_sent() {
    let ratings = json!([{"query": "hat", "ratings": [{"docId": "1", "rating": "1.0"}, {"docId": "3", "rating": 0.5}]}]);
    let id = put("PUT", "/judgments", &judged(&ratings), "judgment_id").await;
    assert_json_snapshot!(
        "ratings_are_kept_as_they_were_sent",
        one("/judgments", &id).await
    );
}

#[rstest]
#[case::no_number(json!([{"query": "hat", "ratings": [{"docId": "1", "rating": "x"}]}]))]
#[case::no_list(json!([{"query": "hat", "ratings": 5}]))]
#[case::no_id(json!([{"query": "hat", "ratings": [{"rating": 1}]}]))]
#[case::no_rating(json!([{"query": "hat", "ratings": [{"docId": "1"}]}]))]
#[tokio::test]
async fn ratings_that_cannot_be_used(#[case] ratings: Value) {
    let id = put("PUT", "/judgments", &judged(&ratings), "judgment_id").await;
    let judgment = done(&format!("/judgments/{id}")).await;
    let why = judgment["metadata"]["error"].as_str().unwrap_or_default();
    let name = std::thread::current().name().unwrap_or_default().to_owned();
    let case = name.rsplit("::").next().unwrap_or_default().to_owned();
    insta::with_settings!({snapshot_suffix => case}, {
        assert_json_snapshot!("ratings_that_cannot_be_used", [&judgment["status"], &json!(why)]);
    });
}

#[rstest]
#[case::query_sets("query_sets")]
#[case::judgments("judgments")]
#[tokio::test]
async fn the_newest_is_listed_first(#[case] things: &str) {
    let path = format!("/{things}");
    let (body, field) = match things {
        "judgments" => (judged(&json!([])), "judgment_id"),
        _ => (
            json!({"name": "words", "querySetQueries": []}),
            "query_set_id",
        ),
    };
    let older = put("PUT", &path, &body, field).await;
    // The last thing that is written of a judgment changes its time too.
    done(&format!("{path}/{older}")).await;
    let newer = put("PUT", &path, &body, field).await;
    done(&format!("{path}/{newer}")).await;
    let place = async |body: Option<Value>, id: &String| {
        let (status, found) = asked("GET", &path, body.as_ref()).await;
        assert_eq!(status, StatusCode::OK, "{found}");
        let hits = found["hits"]["hits"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        hits.iter().position(|hit| hit["_id"] == **id)
    };
    assert!(place(None, &newer).await < place(None, &older).await);
    let oldest = Some(json!({"sort": {"timestamp": {"order": "asc"}}}));
    assert!(place(oldest.clone(), &older).await < place(oldest, &newer).await);
    // One of a page of one is another one or none.
    let one = Some(json!({"size": 1}));
    assert_eq!(place(one, &older).await, None);
}

#[tokio::test]
async fn a_search_finds_some_and_a_delete_removes_one() {
    let name = crate::index::unique_name("set");
    let set = json!({"name": name, "querySetQueries": []});
    let id = put("PUT", "/query_sets", &set, "query_set_id").await;
    let search = json!({"query": {"term": {"name": name}}});
    let found = async |method: &str| {
        let (_, found) = asked(method, "/query_sets/_search", Some(&search)).await;
        found["hits"]["hits"][0]["_id"].clone()
    };
    assert_eq!(
        (found("GET").await, found("POST").await),
        (json!(id), json!(id))
    );

    let path = format!("/query_sets/{id}");
    let (status, deleted) = asked("DELETE", &path, None).await;
    assert_eq!(
        (status, &deleted["result"]),
        (StatusCode::OK, &json!("deleted"))
    );
    let (status, deleted) = asked("DELETE", &path, None).await;
    assert_eq!(
        (status, &deleted["result"]),
        (StatusCode::NOT_FOUND, &json!("not_found"))
    );
    assert_eq!(found("GET").await, Value::Null);
    let (status, missing) = asked("GET", &path, None).await;
    assert_eq!(
        (status, &missing["error"]["reason"]),
        (
            StatusCode::NOT_FOUND,
            &json!(format!("Document not found: {id}"))
        )
    );
}
