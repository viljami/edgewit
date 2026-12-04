//! `GET /` and `HEAD /`: OpenSearch's cluster information API.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/info/>

use edgewit_e2e::{base_url, opensearch_version};
use reqwest::{StatusCode, header::CONTENT_TYPE};
use serde_json::Value;

fn assert_string(body: &Value, pointer: &str) {
    assert!(
        body.pointer(pointer).is_some_and(Value::is_string),
        "{pointer} must be a string in {body}"
    );
}

#[tokio::test]
async fn t001_ac1_get_root_returns_opensearch_cluster_info() {
    let response = reqwest::get(format!("{}/", base_url())).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let content_type = response.headers()[CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(
        content_type.starts_with("application/json"),
        "Content-Type was {content_type}"
    );
    let body: Value = response.json().await.unwrap();
    for pointer in [
        "/name",
        "/cluster_name",
        "/cluster_uuid",
        "/version/build_type",
        "/version/build_hash",
        "/version/build_date",
        "/version/lucene_version",
        "/version/minimum_wire_compatibility_version",
        "/version/minimum_index_compatibility_version",
    ] {
        assert_string(&body, pointer);
    }
    assert_eq!(
        body["tagline"],
        "The OpenSearch Project: https://opensearch.org/"
    );
    assert_eq!(body["version"]["distribution"], "opensearch");
    assert_eq!(body["version"]["number"], opensearch_version().as_str());
    assert!(
        body["version"]["build_snapshot"].is_boolean(),
        "version.build_snapshot must be a bool in {body}"
    );
}

#[tokio::test]
async fn t001_ac3_head_root_returns_200_with_empty_body() {
    let response = reqwest::Client::new()
        .head(format!("{}/", base_url()))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.bytes().await.unwrap().is_empty());
}

#[tokio::test]
async fn t001_ac6_root_pretty_is_multiline_json_with_same_version() {
    let plain: Value = reqwest::get(format!("{}/", base_url()))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let response = reqwest::get(format!("{}/?pretty", base_url()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let text = response.text().await.unwrap();
    let pretty: Value = serde_json::from_str(&text).unwrap();

    assert!(
        text.trim().lines().count() > 1,
        "?pretty body is one line: {text}"
    );
    assert!(plain["version"]["number"].is_string());
    assert_eq!(pretty["version"]["number"], plain["version"]["number"]);
}
