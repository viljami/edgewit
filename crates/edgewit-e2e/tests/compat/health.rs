//! `GET /_cluster/health`: OpenSearch's cluster health API, and its strict query parameters.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-health/>

use std::time::Duration;

use insta::assert_json_snapshot;
use reqwest::{Response, StatusCode};
use rstest::rstest;
use serde_json::Value;

use edgewit_testkit_snapshot::redacting;

use crate::{
    index::quiet_cluster,
    response::{assert_json_content_type, get},
};

/// The cluster name is the deployment's; the shard and task counters follow the cluster's state (OpenSearch
/// creates system indices, Edgewit has none at start).
const CLUSTER_STATE_FIELDS: &[&str] = &[
    ".cluster_name",
    ".active_primary_shards",
    ".active_shards",
    ".relocating_shards",
    ".initializing_shards",
    ".unassigned_shards",
    ".delayed_unassigned_shards",
    ".number_of_pending_tasks",
    ".number_of_in_flight_fetch",
    ".task_max_waiting_in_queue_millis",
    ".active_shards_percent_as_number",
];

/// OpenSearch and Edgewit word an invalid `wait_for_status` differently; the type and status are what clients use.
const ERROR_REASONS: &[&str] = &[".error.reason", ".error.root_cause[].reason"];

async fn get_health(query: &str) -> Response {
    get(&format!("/_cluster/health{query}")).await
}

async fn bad_request_body(response: Response) -> Value {
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    response.json().await.unwrap()
}

#[tokio::test]
async fn t001_ac6_health_pretty_is_multiline_json_with_same_status() {
    let _quiet = quiet_cluster().await;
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

/// AC7 (no parameters), AC9 (`wait_for_status` returns within its timeout) and AC10 (the documented parameters are
/// accepted) all answer with the documented health body.
#[rstest]
#[case::t001_ac7_no_parameters("")]
#[case::t001_ac9_wait_for_status_yellow_within_timeout("?wait_for_status=yellow&timeout=5s")]
#[case::t001_ac10_documented_parameters("?local=true&level=cluster&cluster_manager_timeout=5s")]
#[tokio::test]
async fn t001_health_has_documented_fields(#[case] query: &str) {
    let _quiet = quiet_cluster().await;
    let response = tokio::time::timeout(Duration::from_secs(6), get_health(query))
        .await
        .expect("no response within 6 s");

    assert_eq!(response.status(), StatusCode::OK);
    assert_json_content_type(&response);
    let body: Value = response.json().await.unwrap();
    assert!(
        matches!(body["status"].as_str(), Some("green" | "yellow")),
        "status in {body}"
    );
    assert_eq!(body["timed_out"], false);
    assert!(
        body["number_of_nodes"].as_i64().is_some_and(|n| n >= 1),
        "number_of_nodes in {body}"
    );
    // Status is checked above (green or yellow); OpenSearch may report yellow, so the snapshot redacts it.
    redacting(&[CLUSTER_STATE_FIELDS, &[".status"]].concat()).bind(|| {
        // Several cases or calls share this inline snapshot, which insta rejects unless allowed.
        insta::allow_duplicates! {
            assert_json_snapshot!(body, @r#"
                {
                  "active_primary_shards": "[integer]",
                  "active_shards": "[integer]",
                  "active_shards_percent_as_number": "[float]",
                  "cluster_name": "[string]",
                  "delayed_unassigned_shards": "[integer]",
                  "discovered_cluster_manager": true,
                  "discovered_master": true,
                  "initializing_shards": "[integer]",
                  "number_of_data_nodes": 1,
                  "number_of_in_flight_fetch": "[integer]",
                  "number_of_nodes": 1,
                  "number_of_pending_tasks": "[integer]",
                  "relocating_shards": "[integer]",
                  "status": "[string]",
                  "task_max_waiting_in_queue_millis": "[integer]",
                  "timed_out": false,
                  "unassigned_shards": "[integer]"
                }
            "#);
        }
    });
}

#[tokio::test]
async fn t001_ac11_unrecognized_parameter_is_structured_400() {
    let body = bad_request_body(get_health("?foo=bar").await).await;

    assert_eq!(
        body["error"]["reason"],
        "request [/_cluster/health] contains unrecognized parameter: [foo]"
    );
    assert_eq!(body["error"]["type"], "illegal_argument_exception");
    assert_eq!(body["status"], 400);
    assert_json_snapshot!(body, @r#"
        {
          "error": {
            "reason": "request [/_cluster/health] contains unrecognized parameter: [foo]",
            "root_cause": [
              {
                "reason": "request [/_cluster/health] contains unrecognized parameter: [foo]",
                "type": "illegal_argument_exception"
              }
            ],
            "type": "illegal_argument_exception"
          },
          "status": 400
        }
    "#);
}

#[tokio::test]
async fn t001_ac12_invalid_wait_for_status_is_structured_400() {
    // The route exists, so the 400 below comes from the value, not from an unknown route.
    assert_eq!(get_health("").await.status(), StatusCode::OK);

    let body = bad_request_body(get_health("?wait_for_status=purple").await).await;

    assert_eq!(body["status"], 400);
    assert_eq!(body["error"]["type"], "illegal_argument_exception");
    redacting(ERROR_REASONS).bind(|| {
        assert_json_snapshot!(body, @r#"
            {
              "error": {
                "reason": "[string]",
                "root_cause": [
                  {
                    "reason": "[string]",
                    "type": "illegal_argument_exception"
                  }
                ],
                "type": "illegal_argument_exception"
              },
              "status": 400
            }
        "#);
    });
}
