//! Monitors in a cluster (ADR 0195): any node takes them, the manager runs them, and each sees what its user may.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const MONITORS: &str = "/_plugins/_alerting/monitors";

/// Counts what it finds in `people`, every second.
fn counts() -> Value {
    json!({
        "name": "people",
        "schedule": {"period": {"interval": 1, "unit": "SECONDS"}},
        "inputs": [{"search": {"indices": ["people"], "query": {"query": {"match_all": {}}}}}],
        "triggers": [{
            "id": "T",
            "name": "three",
            "condition": {"script": {"source": "ctx.results[0].hits.total.value == 3"}},
        }],
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_sees_what_the_user_who_wrote_it_may_see() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;

    let monitor = counts().to_string();
    cluster.auth = Some(secured::login("kirk"));
    let (status, made) = cluster
        .call(follower, Method::POST, MONITORS, Some(&monitor))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    // Three of the six documents are kirk's. The alert is found from every node.
    let id = made["_id"].as_str().expect("an id");
    let alerts = format!("{MONITORS}/alerts?monitorId={id}");
    for at in 0..cluster.nodes.len() {
        let is_active = |found: &Value| found["alerts"][0]["state"] == "ACTIVE";
        cluster.wait(at, &alerts, is_active).await;
    }

    let execute = format!("{MONITORS}/{id}/_execute?dryrun=true");
    let (_, ran) = cluster.call(follower, Method::POST, &execute, None).await;
    let source = &ran["input_results"]["results"][0]["hits"]["hits"][0]["_source"];
    assert_eq!(
        (&source["owner"], source.get("ssn")),
        (&json!("kirk"), None),
        "{ran}"
    );

    // The admin sees all six, so the condition does not hold for the admin.
    cluster.auth = Some(secured::login("admin"));
    let (_, ran) = cluster.call(follower, Method::POST, &execute, None).await;
    assert_eq!(ran["trigger_results"]["T"]["triggered"], false, "{ran}");

    // Somebody who may write monitors but not read the index is refused.
    cluster.auth = Some(secured::login("uhura"));
    let (status, answer) = cluster
        .call(follower, Method::POST, MONITORS, Some(&monitor))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        answer.to_string().contains("indices:data/read/search"),
        "{answer}"
    );
}

/// Where it starts is written into an index before the monitor is kept.
#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_of_new_documents_finds_them() {
    let cluster = Cluster::start().await;
    let follower = cluster.follower().await;
    let put = |id: &'static str| {
        let path = format!("/people/_doc/{id}?refresh=true");
        let cluster = &cluster;
        async move {
            let (status, answer) = cluster
                .call(follower, Method::PUT, &path, Some(r#"{"owner":"kirk"}"#))
                .await;
            assert_eq!(status, StatusCode::CREATED, "{answer}");
        }
    };
    put("old").await;
    let monitor = json!({
        "name": "people",
        "monitor_type": "doc_level_monitor",
        "schedule": {"period": {"interval": 1, "unit": "SECONDS"}},
        "inputs": [{"doc_level_input": {"indices": ["people"], "queries": [
            {"id": "q", "name": "kirk", "query": "owner:kirk"},
        ]}}],
        "triggers": [],
    });
    let (status, made) = cluster
        .call(follower, Method::POST, MONITORS, Some(&monitor.to_string()))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    put("new").await;
    let findings = "/_plugins/_alerting/findings/_search";
    for at in 0..cluster.nodes.len() {
        let is_found = |found: &Value| found["total_findings"] == 1;
        let found = cluster.wait(at, findings, is_found).await;
        let finding = &found["findings"][0]["finding"];
        assert_eq!(finding["related_doc_ids"], json!(["new"]));
    }
}

/// Runs the monitor `id`, and tells when it found something.
fn after(id: &str) -> Value {
    json!({
        "name": "watch",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"composite_input": {"sequence": {"delegates": [{"order": 1, "monitor_id": id}]}}}],
        "triggers": [{"chained_alert_trigger": {
            "id": "C",
            "name": "found",
            "severity": "1",
            "condition": {"script": {"source": format!("monitor[id={id}]")}},
            "actions": [],
        }}],
    })
}

/// A workflow searches as its user, and a comment belongs to who wrote it (ADR 0354, 0355).
#[tokio::test(flavor = "multi_thread")]
async fn workflows_and_comments_know_their_users() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;
    let mut monitor = counts();
    monitor["enabled"] = json!(false);
    cluster.auth = Some(secured::login("kirk"));
    let (_, made) = cluster
        .call(follower, Method::POST, MONITORS, Some(&monitor.to_string()))
        .await;
    let workflow = after(made["_id"].as_str().expect("an id")).to_string();
    let workflows = "/_plugins/_alerting/workflows";
    let (status, made) = cluster
        .call(follower, Method::POST, workflows, Some(&workflow))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id = made["_id"].as_str().expect("an id");
    let execute = format!("{workflows}/{id}/_execute");
    let (_, ran) = cluster.call(follower, Method::POST, &execute, None).await;
    assert_eq!(ran["trigger_results"]["C"]["triggered"], true, "{ran}");
    let found = cluster
        .get(follower, &format!("{workflows}/alerts?workflowIds={id}"))
        .await;
    let alert = found["alerts"][0]["id"].as_str().expect("an id");

    let comments = "/_plugins/_alerting/comments";
    let says = json!({"content": "counted again"}).to_string();
    let (status, made) = cluster
        .call(
            follower,
            Method::POST,
            &format!("{comments}/{alert}"),
            Some(&says),
        )
        .await;
    assert_eq!(
        (status, &made["comment"]["user"]),
        (StatusCode::CREATED, &json!("kirk"))
    );
    let comment = format!("{comments}/{}", made["_id"].as_str().expect("an id"));

    // Uhura may write monitors and comments, but not read the index or change what kirk wrote.
    cluster.auth = Some(secured::login("uhura"));
    for (method, path, body, reason) in [
        (
            Method::POST,
            workflows,
            Some(workflow.as_str()),
            "indices:data/read/search",
        ),
        (
            Method::POST,
            execute.as_str(),
            None,
            "indices:data/read/search",
        ),
        (
            Method::PUT,
            comment.as_str(),
            Some(says.as_str()),
            "Comment can only be edited by Admin or author of comment",
        ),
        (
            Method::DELETE,
            comment.as_str(),
            None,
            "Not allowed to delete this comment!",
        ),
    ] {
        let (status, answer) = cluster.call(follower, method, path, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert!(answer.to_string().contains(reason), "{answer}");
    }

    cluster.auth = Some(secured::login("admin"));
    let (status, changed) = cluster
        .call(follower, Method::PUT, &comment, Some(&says))
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let (status, gone) = cluster.call(follower, Method::DELETE, &comment, None).await;
    assert_eq!(status, StatusCode::OK, "{gone}");
}
