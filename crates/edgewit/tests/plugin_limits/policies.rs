//! `plugins.index_state_management.*`.

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::{App, NOW, alone};

const ALLOWED: &str = "plugins.index_state_management.allow_list";
const RESTRICTED: &str = "plugins.index_state_management.restricted_index_pattern";
const DENIED: &str = "plugins.index_state_management.snapshot.deny_list";

/// A policy of one state with `actions`, for new indices that fit `patterns`.
fn policy(actions: &[Value], patterns: &[&str]) -> Value {
    json!({"policy": {
        "description": "d", "default_state": "s", "states": [{"name": "s", "actions": actions}],
        "ism_template": {"index_patterns": patterns, "priority": 1},
    }})
}

/// One ISM run at `now`, in which no step fails.
pub async fn tick(app: &App, now: i64) {
    let failures = run(app, now).await;
    assert!(failures.is_empty(), "{failures:?}");
}

/// One ISM run at `now`: what failed.
pub async fn run(app: &App, now: i64) -> Vec<String> {
    let (engine, node, api) = (
        Arc::clone(&app.engine),
        Arc::clone(&app.node),
        app.api.clone(),
    );
    let data = app.data.path().to_owned();
    let run = move || {
        let storage = || Ok(vec![edgewit::sm_jobs::local_storage(&engine, &data)]);
        edgewit::sm_jobs::ism_tick(&engine, &node, &api, &Arc::default(), &storage, now)
    };
    tokio::task::spawn_blocking(run).await.expect("a run")
}

async fn explain(app: &App, index: &str) -> Value {
    let path = format!("GET /_plugins/_ism/explain/{index}");
    app.ok(&path, None).await[index].take()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_has_only_allowed_actions() {
    let app = alone(json!({ALLOWED: ["delete", "open"]})).await;
    let put = "PUT /_plugins/_ism/policies/p";
    let actions = [
        json!({"close": {}}),
        json!({"read_only": {}}),
        json!({"open": {}}),
        json!({"close": {}}),
    ];
    let (status, answer) = app.call(put, Some(policy(&actions, &["x"]))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let why = "You have actions that are not allowed in your policy [close, read_only]";
    assert_eq!(answer, why);
    app.ok(put, Some(policy(&actions[2..3], &["x"]))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_action_that_is_no_longer_allowed_fails_the_policy() {
    let app = alone(json!({})).await;
    let read_only = policy(&[json!({"read_only": {}})], &["logs"]);
    app.ok("PUT /_plugins/_ism/policies/p", Some(read_only))
        .await;
    app.ok("PUT /logs", None).await;
    app.set(json!({ALLOWED: ["delete"]})).await;
    for run in 0..3 {
        tick(&app, NOW + run * 60_000).await;
    }
    let explained = explain(&app, "logs").await;
    let why = "Attempted to execute action=read_only which is not allowed.";
    assert_eq!(explained["info"]["message"], why, "{explained}");
    assert_eq!(explained["retry_info"]["failed"], true, "{explained}");
    let settings = app.ok("GET /logs/_settings", None).await;
    assert_eq!(settings["logs"]["settings"]["index"]["blocks"], json!(null));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restricted_index_gets_no_policy() {
    let app = alone(json!({RESTRICTED: "audit-.*"})).await;
    let any = policy(&[json!({"open": {}})], &["*"]);
    app.ok("PUT /_plugins/_ism/policies/p", Some(any)).await;
    for index in ["audit-1", "logs"] {
        app.ok(&format!("PUT /{index}"), None).await;
    }
    let policy =
        |explained: &Value| explained["index.plugins.index_state_management.policy_id"].clone();
    assert_eq!(policy(&explain(&app, "audit-1").await), json!(null));
    assert_eq!(policy(&explain(&app, "logs").await), "p");

    let add = "POST /_plugins/_ism/add/audit-1";
    let answer = app.ok(add, Some(json!({"policy_id": "p"}))).await;
    let failed = &answer["failed_indices"][0];
    let why = "Matches restricted index pattern defined in the cluster setting";
    assert_eq!(failed["index_name"], "audit-1");
    assert_eq!(failed["reason"], why);
    assert_eq!(answer["updated_indices"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_repository_gets_no_snapshot() {
    let app = alone(json!({DENIED: ["cloud-*", "old"]})).await;
    let snapshot =
        json!({"retry": {"count": 0}, "snapshot": {"repository": "cloud-1", "snapshot": "s"}});
    let policy = policy(&[snapshot], &["logs"]);
    app.ok("PUT /_plugins/_ism/policies/p", Some(policy)).await;
    app.ok("PUT /logs", None).await;
    for run in 0..3 {
        tick(&app, NOW + run * 60_000).await;
    }
    let explained = explain(&app, "logs").await;
    let why = "Snapshot repository [cloud-1] is blocked in [cloud-*, old] [index=logs]";
    assert_eq!(explained["info"]["message"], why, "{explained}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_interval_of_the_configuration_counts_until_the_setting_is_there() {
    use std::time::Duration;
    let app = alone(json!({})).await;
    let configured = Duration::from_secs(7);
    let pause = || edgewit::sm_jobs::ism_pause(&app.node, configured);
    assert_eq!(pause(), configured);
    app.set(json!({"plugins.index_state_management.job_interval": 2}))
        .await;
    assert_eq!(pause(), Duration::from_secs(120));
}
