//! The snapshot management policy API (ADR 0072): create, update, get, list, start, stop, explain and delete, with
//! OpenSearch's answers and refusals.

use std::sync::Arc;

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

fn server() -> (TestServer, TempDir) {
    let data = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    (TestServer::new(edgewit::app(Arc::new(engine))), data)
}

fn daily() -> Value {
    json!({
        "description": "Daily snapshot policy",
        "creation": {"schedule": {"cron": {"expression": "0 8 * * *", "timezone": "UTC"}}, "time_limit": "1h"},
        "deletion": {"schedule": {"cron": {"expression": "0 1 * * *", "timezone": "UTC"}},
                     "condition": {"max_age": "7d", "max_count": 21, "min_count": 7}},
        "snapshot_config": {"indices": "*", "repository": "backups"}
    })
}

#[tokio::test]
async fn a_policy_is_created_read_updated_and_deleted() {
    let (server, _data) = server();
    let created = server
        .post("/_plugins/_sm/policies/daily-policy")
        .json(&daily())
        .await;
    created.assert_status(axum::http::StatusCode::CREATED);
    assert_eq!(
        created.header("location"),
        "/_plugins/_sm/policies/daily-policy"
    );
    let created: Value = created.json();
    assert_eq!(created["_id"], "daily-policy-sm-policy");
    assert_eq!(created["_version"], 1);
    assert_eq!(created["sm_policy"]["name"], "daily-policy");
    assert_eq!(created["sm_policy"]["enabled"], true);
    assert_eq!(
        created["sm_policy"]["schedule"]["interval"]["unit"],
        "Minutes"
    );

    let conflict = server
        .post("/_plugins/_sm/policies/daily-policy")
        .json(&daily())
        .expect_failure()
        .await;
    conflict.assert_status(axum::http::StatusCode::CONFLICT);
    assert_eq!(
        conflict.json::<Value>()["error"]["reason"],
        "[daily-policy-sm-policy]: version conflict, document already exists (current version [1])"
    );

    let got: Value = server
        .get("/_plugins/_sm/policies/daily-policy")
        .await
        .json();
    assert_eq!(got["sm_policy"], created["sm_policy"]);

    let mut changed = daily();
    changed["description"] = json!("changed");
    let seq_no = created["_seq_no"].as_u64().unwrap();
    let updated: Value = server
        .put(&format!(
            "/_plugins/_sm/policies/daily-policy?if_seq_no={seq_no}&if_primary_term=1"
        ))
        .json(&changed)
        .await
        .json();
    assert_eq!(updated["_version"], 2);
    assert_eq!(updated["sm_policy"]["description"], "changed");

    let deleted: Value = server
        .delete("/_plugins/_sm/policies/daily-policy")
        .await
        .json();
    assert_eq!(deleted["result"], "deleted");
    assert_eq!(deleted["_id"], "daily-policy-sm-policy");
    let missing = server
        .get("/_plugins/_sm/policies/daily-policy")
        .expect_failure()
        .await;
    missing.assert_status_not_found();
    assert_eq!(missing.json::<Value>()["error"]["type"], "status_exception");
    assert_eq!(
        missing.json::<Value>()["error"]["reason"],
        "Snapshot management policy not found"
    );
}

#[tokio::test]
async fn an_update_needs_the_seq_no_and_primary_term() {
    let (server, _data) = server();
    server
        .post("/_plugins/_sm/policies/p")
        .json(&daily())
        .await
        .assert_status(axum::http::StatusCode::CREATED);
    let refused = server
        .put("/_plugins/_sm/policies/p")
        .json(&daily())
        .expect_failure()
        .await;
    refused.assert_status_bad_request();
    assert_eq!(
        refused.json::<Value>()["error"]["reason"],
        "Validation Failed: 1: Sequence number and primary term must be provided when updating a snapshot management \
         policy;"
    );
}

#[tokio::test]
async fn policies_are_listed_started_stopped_and_explained() {
    let (server, _data) = server();
    for name in ["daily-a", "daily-b", "weekly"] {
        server
            .post(&format!("/_plugins/_sm/policies/{name}"))
            .json(&daily())
            .await
            .assert_status(axum::http::StatusCode::CREATED);
    }
    let all: Value = server.get("/_plugins/_sm/policies").await.json();
    assert_eq!(all["total_policies"], 3);
    assert!(all["policies"][0].get("_version").is_none(), "{all}");
    let page: Value = server
        .get("/_plugins/_sm/policies?queryString=daily*&sortOrder=desc&size=1")
        .await
        .json();
    assert_eq!(page["total_policies"], 2);
    assert_eq!(page["policies"][0]["sm_policy"]["name"], "daily-b");

    let stopped: Value = server
        .post("/_plugins/_sm/policies/weekly/_stop")
        .await
        .json();
    assert_eq!(stopped, json!({"acknowledged": true}));
    let explained: Value = server
        .get("/_plugins/_sm/policies/daily-a,week*/_explain")
        .await
        .json();
    let policies = explained["policies"].as_array().unwrap();
    assert_eq!(policies.len(), 2, "{explained}");
    assert_eq!(policies[0]["name"], "daily-a");
    assert_eq!(policies[0]["creation"]["current_state"], "CREATION_START");
    assert_eq!(policies[0]["deletion"]["current_state"], "DELETION_START");
    assert!(
        policies[0]["creation"]["trigger"]["time"].is_i64(),
        "{explained}"
    );
    assert_eq!(policies[1]["name"], "weekly");
    assert_eq!(policies[1]["enabled"], false);

    server
        .post("/_plugins/_sm/policies/weekly/_start")
        .await
        .assert_status_ok();
    let weekly: Value = server.get("/_plugins/_sm/policies/weekly").await.json();
    assert_eq!(weekly["sm_policy"]["enabled"], true);
    assert!(weekly["sm_policy"]["enabled_time"].is_i64());
}

#[tokio::test]
async fn a_refused_policy_gets_opensearch_reasons() {
    let (server, _data) = server();
    for (name, body, reason) in [
        ("Daily", daily(), "Policy name must be lowercase."),
        (
            "p",
            json!({"snapshot_config": {"repository": "r"}}),
            "Must provide either creation or deletion configuration.",
        ),
    ] {
        let refused = server
            .post(&format!("/_plugins/_sm/policies/{name}"))
            .json(&body)
            .expect_failure()
            .await;
        refused.assert_status_bad_request();
        let error = refused.json::<Value>()["error"].clone();
        assert_eq!(error["type"], "illegal_argument_exception");
        assert_eq!(error["reason"], reason);
    }
}
