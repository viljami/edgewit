//! `GET /_cluster/health`: OpenSearch's cluster health API, and its strict query parameters.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-health/>

use std::time::Duration;

use edgewit_e2e::base_url;
use reqwest::{Response, StatusCode, header::CONTENT_TYPE};
use serde_json::{Value, json};

async fn get_health(query: &str) -> Response {
    reqwest::get(format!("{}/_cluster/health{query}", base_url()))
        .await
        .unwrap()
}

/// Asserts 200, a JSON content type and the documented health body fields with their types (AC7).
async fn assert_health_body(response: Response) -> Value {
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

    assert!(body["cluster_name"].is_string(), "cluster_name in {body}");
    assert!(
        matches!(body["status"].as_str(), Some("green" | "yellow")),
        "status in {body}"
    );
    assert_eq!(body["timed_out"], false);
    assert!(
        body["number_of_nodes"].as_i64().is_some_and(|n| n >= 1),
        "number_of_nodes in {body}"
    );
    for field in ["discovered_cluster_manager", "discovered_master"] {
        assert!(body[field].is_boolean(), "{field} must be a bool in {body}");
    }
    for field in [
        "number_of_data_nodes",
        "active_primary_shards",
        "active_shards",
        "relocating_shards",
        "initializing_shards",
        "unassigned_shards",
        "delayed_unassigned_shards",
        "number_of_pending_tasks",
        "number_of_in_flight_fetch",
        "task_max_waiting_in_queue_millis",
    ] {
        assert!(
            body[field].is_i64() || body[field].is_u64(),
            "{field} must be an integer in {body}"
        );
    }
    assert!(
        body["active_shards_percent_as_number"].is_number(),
        "active_shards_percent_as_number must be a number in {body}"
    );
    body
}

#[tokio::test]
async fn t001_ac6_health_pretty_is_multiline_json_with_same_status() {
    let plain: Value = get_health("").await.json().await.unwrap();

    let response = get_health("?pretty").await;
    assert_eq!(response.status(), StatusCode::OK);
    let text = response.text().await.unwrap();
    let pretty: Value = serde_json::from_str(&text).unwrap();

    assert!(
        text.trim().lines().count() > 1,
        "?pretty body is one line: {text}"
    );
    assert!(plain["status"].is_string(), "status in {plain}");
    assert_eq!(pretty["status"], plain["status"]);
}

#[tokio::test]
async fn t001_ac7_health_has_documented_fields() {
    assert_health_body(get_health("").await).await;
}

#[tokio::test]
async fn t001_ac9_wait_for_status_yellow_returns_within_timeout() {
    let response = tokio::time::timeout(
        Duration::from_secs(6),
        get_health("?wait_for_status=yellow&timeout=5s"),
    )
    .await
    .expect("no response within 6 s");

    let body = assert_health_body(response).await;
    assert_eq!(body["timed_out"], false);
}

#[tokio::test]
async fn t001_ac10_documented_parameters_are_accepted() {
    let response = get_health("?local=true&level=cluster&cluster_manager_timeout=5s").await;

    assert_health_body(response).await;
}

#[tokio::test]
async fn t001_ac11_unrecognized_parameter_is_structured_400() {
    let response = get_health("?foo=bar").await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let reason = "request [/_cluster/health] contains unrecognized parameter: [foo]";
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body,
        json!({
            "error": {
                "root_cause": [{"type": "illegal_argument_exception", "reason": reason}],
                "type": "illegal_argument_exception",
                "reason": reason,
            },
            "status": 400,
        })
    );
}

#[tokio::test]
async fn t001_ac12_invalid_wait_for_status_is_structured_400() {
    // The route exists, so the 400 below comes from the value, not from an unknown route.
    assert_eq!(get_health("").await.status(), StatusCode::OK);

    let response = get_health("?wait_for_status=purple").await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["status"], 400);
    assert_eq!(body["error"]["type"], "illegal_argument_exception");
    assert!(
        body["error"]["reason"].is_string(),
        "error.reason in {body}"
    );
    assert!(
        body["error"]["root_cause"][0]["type"].is_string(),
        "error.root_cause[0].type in {body}"
    );
}
