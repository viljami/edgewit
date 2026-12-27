//! Workflows that set things up (ADR 0430): the cluster manager carries them out, whichever node is asked, and with the rights
//! of the user who asks.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const FLOWS: &str = "/_plugins/_flow_framework/workflow";

fn template(index: &str) -> String {
    let nodes = json!([
        {"id": "p", "type": "create_ingest_pipeline", "user_inputs": {"pipeline_id": "tidy", "configurations": {"processors": []}}},
        {"id": "i", "type": "create_index", "previous_node_inputs": {"p": "pipeline_id"},
            "user_inputs": {"index_name": index, "configurations": {}}},
    ]);
    json!({"name": "t", "workflows": {"provision": {"nodes": nodes}}}).to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_has_the_rights_of_its_user() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    cluster.auth = Some(secured::login("uhura"));
    let path = format!("{FLOWS}?provision=true&wait_for_completion_timeout=20s");
    let create = async |index: &str| -> (StatusCode, Value) {
        let body = template(index);
        cluster
            .call(follower, Method::POST, &path, Some(&body))
            .await
    };
    let (status, done) = create("open-a").await;
    assert_eq!(
        (status, &done["state"]),
        (StatusCode::ACCEPTED, &json!("COMPLETED")),
        "{done}"
    );
    let id = done["workflow_id"].as_str().expect("an id");
    for at in 0..cluster.nodes.len() {
        let status = format!("{FLOWS}/{id}/_status");
        cluster
            .wait(at, &status, |state| state["state"] == "COMPLETED")
            .await;
    }
    let (status, refused) = create("people").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let reason = refused["error"].as_str().unwrap_or_default();
    assert!(
        reason.contains("during step i, no permissions for [indices:admin/create]"),
        "{reason}"
    );
    assert!(reason.ends_with("restStatus: FORBIDDEN"), "{reason}");

    // Somebody who may do nothing with workflows is told so.
    cluster.auth = Some(secured::login("nobody"));
    let (status, _) = cluster
        .call(follower, Method::GET, &format!("{FLOWS}/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
