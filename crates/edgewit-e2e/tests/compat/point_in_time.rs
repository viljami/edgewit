//! Point in time: `POST /{index}/_search/point_in_time`, a search with `pit`, `GET /_search/point_in_time/_all` and
//! `DELETE /_search/point_in_time`.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/point-in-time-api/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index on two shards holding documents `1` to `4`, each with `n` its number, refreshed.
async fn numbered(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    for n in 1..=4 {
        let source = json!({"n": n}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}/_doc/{n}"), Some(&source)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;
    name
}

fn ids(page: &Value) -> Vec<&str> {
    page["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["_id"].as_str().expect("_id"))
        .collect()
}

#[tokio::test]
async fn a_point_in_time_pages_over_the_index_as_it_was_then_is_freed() {
    let name = numbered("pit-pages").await;

    let created = ok(
        "POST",
        &format!("/{name}/_search/point_in_time?keep_alive=1m"),
        None,
    )
    .await;
    let id = created["pit_id"].clone();
    let (status, answer) = call(
        "PUT",
        &format!("/{name}/_doc/5?refresh=true"),
        Some(r#"{"n":5}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let search = |after: Option<Value>| {
        let mut body =
            json!({"size": 3, "pit": {"id": id, "keep_alive": "2m"}, "sort": [{"n": "asc"}]});
        if let Some(after) = after {
            body["search_after"] = after;
        }
        body.to_string()
    };
    let first = ok("POST", "/_search", Some(&search(None))).await;
    let second = ok(
        "POST",
        "/_search",
        Some(&search(Some(first["hits"]["hits"][2]["sort"].clone()))),
    )
    .await;
    let listed = ok("GET", "/_search/point_in_time/_all", None).await;
    let body = json!({"pit_id": [id]}).to_string();
    let deleted = ok("DELETE", "/_search/point_in_time", Some(&body)).await;
    let (status, gone) = call(
        "POST",
        "/_search",
        Some(&json!({"pit": {"id": id}}).to_string()),
    )
    .await;

    delete_index_quietly(&name).await;
    assert!(id.is_string(), "{created}");
    assert_eq!(created["_shards"]["total"], 2, "{created}");
    assert!(created["creation_time"].is_u64(), "{created}");
    assert_eq!(first["pit_id"], id, "{first}");
    assert_eq!(first["hits"]["total"]["value"], 4, "{first}");
    assert_eq!(ids(&first), ["1", "2", "3"]);
    assert_eq!(first["hits"]["hits"][2]["sort"], json!([3]), "{first}");
    assert_eq!(ids(&second), ["4"], "{second}");
    let mine: Vec<&Value> = listed["pits"]
        .as_array()
        .expect("pits")
        .iter()
        .filter(|pit| pit["pit_id"] == id)
        .collect();
    assert_eq!(mine.len(), 1, "{listed}");
    assert_eq!(mine[0]["keep_alive"], 120_000, "{listed}");
    assert_eq!(mine[0]["creation_time"], created["creation_time"]);
    assert_eq!(
        deleted,
        json!({"pits": [{"successful": true, "pit_id": id}]})
    );
    assert_eq!(status, StatusCode::NOT_FOUND, "{gone}");
    assert_eq!(gone["error"]["type"], "search_phase_execution_exception");
    assert_eq!(
        gone["error"]["root_cause"][0]["type"],
        "search_context_missing_exception"
    );
}

#[rstest]
#[case::no_keep_alive(
    "POST",
    "/{index}/_search/point_in_time",
    None,
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: keep alive not specified;"
)]
#[case::keep_alive_too_long(
    "POST",
    "/{index}/_search/point_in_time?keep_alive=2d",
    None,
    400,
    "illegal_argument_exception",
    "Keep alive for request (2d) is too large. It must be less than (1d). This limit can be set by changing the \
     [point_in_time.max_keep_alive] cluster level setting."
)]
#[case::on_an_index_path(
    "POST",
    "/{index}/_search",
    Some(r#"{"pit":{"id":"x"}}"#),
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: [indices] cannot be used with point in time;"
)]
#[case::bad_id(
    "POST",
    "/_search",
    Some(r#"{"pit":{"id":"garbage"}}"#),
    400,
    "illegal_argument_exception",
    "invalid id: [garbage]"
)]
#[case::delete_bad_id(
    "DELETE",
    "/_search/point_in_time",
    Some(r#"{"pit_id":"garbage"}"#),
    400,
    "illegal_argument_exception",
    "invalid id: [garbage]"
)]
#[case::delete_none(
    "DELETE",
    "/_search/point_in_time",
    None,
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: no pit ids specified;"
)]
#[tokio::test]
async fn a_point_in_time_refuses_what_opensearch_refuses(
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Option<&str>,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let name = numbered("pit-refused").await;

    let answer = refused(method, &path.replace("{index}", &name), body).await;

    delete_index_quietly(&name).await;
    assert_eq!(answer, (status, kind.to_owned(), reason.to_owned()));
}
