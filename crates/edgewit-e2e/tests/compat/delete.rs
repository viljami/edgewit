//! `DELETE /{index}` over multi-target expressions, and recreating a deleted name.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/delete-index/>
//!
//! Every name is under the test's own unique prefix: the oracle and the shared Edgewit container serve other tests,
//! so nothing here deletes `_all` or a bare `*` (the Edgewit suite does, in a container of its own).

use reqwest::{Response, StatusCode};
use serde_json::{Value, json};

use crate::index::{delete_index_quietly, get_index, put_index, unique_name};
use edgewit_e2e::base_url;

async fn delete(expr: &str) -> Response {
    reqwest::Client::new()
        .delete(format!("{}/{expr}", base_url()))
        .send()
        .await
        .unwrap()
}

async fn head_status(name: &str) -> StatusCode {
    reqwest::Client::new()
        .head(format!("{}/{name}", base_url()))
        .send()
        .await
        .unwrap()
        .status()
}

async fn create(name: &str, mappings: Value) {
    let body = json!({"settings": {"number_of_replicas": 0}, "mappings": mappings});
    let response = put_index(name, Some(&body)).await;
    assert_eq!(response.status(), StatusCode::OK, "PUT /{name}");
}

async fn assert_acknowledged(response: Response, what: &str) {
    assert_eq!(response.status(), StatusCode::OK, "{what}");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body, json!({"acknowledged": true}), "{what}");
}

async fn assert_not_found(response: Response, missing: &str, what: &str) {
    assert_eq!(response.status(), StatusCode::NOT_FOUND, "{what}");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["status"], 404, "{what}: {body}");
    assert_eq!(
        body["error"]["type"], "index_not_found_exception",
        "{what}: {body}"
    );
    assert_eq!(
        body["error"]["reason"],
        format!("no such index [{missing}]"),
        "{what}: {body}"
    );
}

#[tokio::test]
async fn delete_resolves_names_lists_and_wildcards() {
    let prefix = unique_name("delete");
    let [a, b, c] = ["a", "b", "c"].map(|suffix| format!("{prefix}-{suffix}"));
    let missing = format!("{prefix}-missing");
    for name in [&a, &b, &c] {
        create(name, json!({})).await;
    }

    assert_acknowledged(delete(&a).await, "one name").await;
    assert_eq!(head_status(&a).await, StatusCode::NOT_FOUND);

    let list = delete(&format!("{b},{missing}")).await;
    assert_not_found(list, &missing, "list with a missing name").await;
    assert_eq!(head_status(&b).await, StatusCode::OK, "nothing deleted");

    assert_acknowledged(
        delete(&format!("{prefix}-zzz*")).await,
        "glob matching nothing",
    )
    .await;
    assert_not_found(delete(&missing).await, &missing, "missing name").await;

    assert_acknowledged(delete(&format!("{prefix}-*")).await, "glob").await;
    assert_eq!(head_status(&b).await, StatusCode::NOT_FOUND);
    assert_eq!(head_status(&c).await, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn recreated_index_is_fresh() {
    let name = unique_name("recreate");
    create(&name, json!({"properties": {"old": {"type": "keyword"}}})).await;
    let first_uuid = get_index(&name).await["settings"]["index"]["uuid"].clone();
    assert_acknowledged(delete(&name).await, "delete").await;

    create(&name, json!({"properties": {"new": {"type": "long"}}})).await;
    let index = get_index(&name).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        index["mappings"]["properties"],
        json!({"new": {"type": "long"}}),
        "{index}"
    );
    assert_ne!(index["settings"]["index"]["uuid"], first_uuid, "{index}");
}
