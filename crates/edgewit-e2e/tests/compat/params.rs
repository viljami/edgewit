//! Query parameters of the index routes: OpenSearch's timeout parameters are accepted, `?pretty` works, and an
//! unknown parameter is OpenSearch's 400.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/delete-index/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    response::get,
};
use edgewit_e2e::base_url;

async fn put_green(path_and_query: &str) -> (StatusCode, Value) {
    let response = reqwest::Client::new()
        .put(format!("{}{path_and_query}", base_url()))
        .json(&json!({"settings": {"number_of_replicas": 0}}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

#[tokio::test]
async fn index_routes_accept_timeouts_and_pretty() {
    let name = unique_name("params");

    let created = put_green(&format!(
        "/{name}?timeout=30s&cluster_manager_timeout=30s&wait_for_active_shards=1"
    ))
    .await;
    let deleted = reqwest::Client::new()
        .delete(format!(
            "{}/{name}?timeout=30s&cluster_manager_timeout=30s",
            base_url()
        ))
        .send()
        .await
        .unwrap();
    let deleted = (deleted.status(), deleted.json::<Value>().await.unwrap());
    let recreated = put_green(&format!("/{name}")).await;
    let pretty = get(&format!("/{name}?pretty")).await;
    let pretty = (pretty.status(), pretty.text().await.unwrap());

    delete_index_quietly(&name).await;
    assert_eq!(created.0, StatusCode::OK, "{}", created.1);
    assert_eq!(created.1["acknowledged"], true);
    assert_eq!(deleted, (StatusCode::OK, json!({"acknowledged": true})));
    assert_eq!(recreated.0, StatusCode::OK, "{}", recreated.1);
    assert_eq!(pretty.0, StatusCode::OK);
    assert!(pretty.1.lines().count() > 1, "{}", pretty.1);
    let parsed: Value = serde_json::from_str(&pretty.1).expect("pretty body is JSON");
    assert!(parsed.get(&name).is_some(), "{parsed}");
}

#[tokio::test]
async fn get_index_rejects_unknown_parameter() {
    let name = unique_name("params-unknown");
    let (status, body) = put_green(&format!("/{name}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let response = get(&format!("/{name}?foo=bar")).await;
    let status = response.status();
    let body: Value = response.json().await.unwrap();

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["type"], "illegal_argument_exception");
    assert_eq!(
        body["error"]["reason"],
        format!("request [/{name}] contains unrecognized parameter: [foo]")
    );
}
