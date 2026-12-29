//! ISM's actions that make a job or send a message (ADR 0305), against the node's own API.

use std::time::{Duration, Instant};

use axum::{Router, http::StatusCode, routing::post};
use edgewit::{forward::run::Source, transforms::job};
use edgewit_core::search::now;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{
    Node,
    ism::{NOW, explain, explain_index, tick},
    node,
};

/// Three sales of two shops in `logs`, under a policy whose one state runs `action`.
async fn managed(action: Value) -> Node {
    let node = node().await;
    let mappings = json!({"properties": {
        "at": {"type": "date"}, "shop": {"type": "keyword"}, "price": {"type": "integer"}
    }});
    let mapped = node.server.put("/logs/_mapping").json(&mappings).await;
    mapped.assert_status_ok();
    for (shop, price) in [("a", 1), ("a", 2), ("b", 5)] {
        let sale = json!({"at": "2023-11-14T10:00:00Z", "shop": shop, "price": price});
        let sold = node
            .server
            .post("/logs/_doc?refresh=true")
            .json(&sale)
            .await;
        sold.assert_status(StatusCode::CREATED);
    }
    let policy = json!({"policy": {
        "description": "d", "default_state": "only", "states": [{"name": "only", "actions": [action]}]
    }});
    let put = node.server.put("/_plugins/_ism/policies/p").json(&policy);
    put.await.assert_status(StatusCode::CREATED);
    let added = node.server.post("/_plugins/_ism/add/logs");
    let added = added.json(&json!({"policy_id": "p"})).await;
    added.assert_status_ok();
    tick(&node, NOW).await;
    node
}

/// Runs ISM every minute from `start` until the step is completed, which `work` helps on, and answers the message.
async fn finished(node: &Node, start: i64, step: &str, work: impl Fn()) -> String {
    finished_on(node, "logs", start, step, work).await
}

/// As [`finished`], for the policy of `index`.
async fn finished_on(node: &Node, index: &str, start: i64, step: &str, work: impl Fn()) -> String {
    let started = Instant::now();
    for run in 1.. {
        work();
        tick(node, start + run * 60_000).await;
        let explained = explain_index(node, index).await;
        let shown = &explained["step"];
        if shown["name"] == step && shown["step_status"] == "completed" {
            return explained["info"]["message"].as_str().unwrap().to_owned();
        }
        assert_ne!(shown["step_status"], "failed", "{explained}");
        assert!(started.elapsed() < Duration::from_secs(20), "{explained}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    unreachable!()
}

async fn count(node: &Node, index: &str) -> Value {
    let refreshed = node.server.post(&format!("/{index}/_refresh")).await;
    refreshed.assert_status_ok();
    let counted: Value = node.server.get(&format!("/{index}/_count")).await.json();
    counted["count"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rollup_action_rolls_the_index_up_once() {
    let node = managed(json!({"rollup": {"ism_rollup": {
        "description": "by shop", "target_index": "rolled_{{ctx.index}}", "page_size": 10,
        "dimensions": [
            {"date_histogram": {"source_field": "at", "fixed_interval": "1h"}},
            {"terms": {"source_field": "shop"}}
        ],
        "metrics": [{"source_field": "price", "metrics": [{"sum": {}}]}]
    }}}))
    .await;
    let engine = node.parts().0;
    // The node's API made the job, by the real clock.
    let work = || tokio::task::block_in_place(|| engine.run_rollups(now() + 120_000));
    let told = finished(&node, NOW, "wait_for_rollup_completion", work).await;
    assert!(told.ends_with("completed [index=logs]"), "{told}");
    let jobs: Value = node.server.get("/_plugins/_rollup/jobs").await.json();
    assert_eq!(jobs["total_rollups"], 1, "{jobs}");
    let job = &jobs["rollups"][0]["rollup"];
    assert_eq!(job["source_index"], "logs");
    assert_eq!(job["target_index"], "rolled_logs");
    assert_eq!(job["enabled"], false, "it ran once: {job}");
    let mapping: Value = node.server.get("/rolled_logs/_mapping").await.json();
    assert!(mapping["rolled_logs"].is_object(), "{mapping}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transform_action_writes_its_target_once() {
    let node = managed(json!({"transform": {"ism_transform": {
        "description": "by shop", "target_index": "shops", "page_size": 10,
        "groups": [{"terms": {"source_field": "shop"}}],
        "aggregations": {"sum": {"sum": {"field": "price"}}}
    }}}))
    .await;
    let (engine, api) = node.parts();
    let source = Source {
        engine,
        node: node.state.clone(),
        cluster: None,
    };
    job::start(source, api);
    // The job is made to start in three seconds, by the real clock.
    let told = finished(
        &node,
        now() - 57_000,
        "wait_for_transform_completion",
        || (),
    )
    .await;
    assert!(told.ends_with("completed [index=logs]"), "{told}");
    assert_eq!(count(&node, "shops").await, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transform_without_a_field_of_its_source_is_not_made() {
    let node = managed(
        json!({"retry": {"count": 0}, "transform": {"ism_transform": {
            "description": "d", "target_index": "shops", "page_size": 10,
            "groups": [{"terms": {"source_field": "nope"}}]
        }}}),
    )
    .await;
    tick(&node, NOW + 1000).await;
    let explained = explain(&node).await;
    assert_eq!(explained["step"]["step_status"], "failed", "{explained}");
    assert_eq!(
        explained["info"]["cause"],
        "Cannot find field [nope] that can be grouped as [terms] in [logs]."
    );
}

/// A server that hands on the text of every request.
async fn listener() -> (String, mpsc::UnboundedReceiver<String>) {
    let (told, heard) = mpsc::unbounded_channel();
    let hear = move |body: String| async move {
        told.send(body).unwrap();
    };
    let router = Router::new().route("/hook", post(hear));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, heard)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_reaches_an_address_of_the_policy() {
    let (url, mut heard) = listener().await;
    let node = managed(json!({"notification": {
        "destination": {"custom_webhook": {"url": url}},
        "message_template": {"source": "{{ctx.index}} is in {{ctx.state.name}}"}
    }}))
    .await;
    let told = finished(&node, NOW, "attempt_notification", || ()).await;
    assert_eq!(told, "Successfully sent notification [index=logs]");
    assert_eq!(heard.recv().await.unwrap(), "logs is in only");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_reaches_a_channel() {
    let (url, mut heard) = listener().await;
    let node = managed(
        json!({"retry": {"count": 1, "delay": "1s"}, "notification": {
            "channel": {"id": "c"}, "message_template": {"source": "{{ctx.index}}"}
        }}),
    )
    .await;
    tick(&node, NOW + 1000).await;
    let explained = explain(&node).await;
    assert_eq!(
        explained["info"]["message"],
        "Failed to send notification [index=logs]"
    );
    let cause = explained["info"]["cause"].as_str().unwrap();
    assert!(cause.contains("not found"), "{cause}");

    let channel = json!({"config_id": "c", "config": {
        "name": "hook", "config_type": "webhook", "webhook": {"url": url}
    }});
    let made = node.server.post("/_plugins/_notifications/configs");
    made.json(&channel).await.assert_status_ok();
    finished_after(&node).await;
    assert_eq!(heard.recv().await.unwrap(), "logs");
}

/// The next run, which sends the message.
async fn finished_after(node: &Node) {
    tick(node, NOW + 2000).await;
    let explained = explain(node).await;
    assert_eq!(explained["step"]["step_status"], "completed", "{explained}");
}

/// Three shards, of which the policy makes one, and an alias that follows.
#[tokio::test(flavor = "multi_thread")]
async fn a_shrink_action_copies_the_index_into_fewer_shards() {
    let node = node().await;
    let index = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 0},
        "aliases": {"sales": {}}
    });
    let created = node.server.put("/wide").json(&index).await;
    created.assert_status_ok();
    for id in 0..20 {
        let sold = node.server.put(&format!("/wide/_doc/{id}?refresh=true"));
        let sold = sold.json(&json!({"n": id})).await;
        sold.assert_status(StatusCode::CREATED);
    }
    let shrink = json!({"shrink": {
        "num_new_shards": 1, "force_unsafe": true, "switch_aliases": true,
        "target_index_name_template": {"source": "small-{{ctx.index}}"}
    }});
    let policy = json!({"policy": {
        "description": "d", "default_state": "only", "states": [{"name": "only", "actions": [shrink]}]
    }});
    let put = node.server.put("/_plugins/_ism/policies/s").json(&policy);
    put.await.assert_status(StatusCode::CREATED);
    let added = node.server.post("/_plugins/_ism/add/wide");
    let added = added.json(&json!({"policy_id": "s"})).await;
    added.assert_status_ok();
    tick(&node, NOW).await;

    let told = finished_on(&node, "wide", NOW, "wait_for_shrink_step", || ()).await;

    assert_eq!(told, "Shrink finished successfully.");
    assert_eq!(count(&node, "small-wide").await, 20);
    let small: Value = node.server.get("/small-wide").await.json();
    let small = &small["small-wide"];
    assert_eq!(small["settings"]["index"]["number_of_shards"], "1");
    assert_eq!(small["settings"]["index"]["blocks"]["write"], "true");
    assert_eq!(small["aliases"], json!({"sales": {}}));
    let written = node.server.post("/wide/_doc").json(&json!({"n": 1})).await;
    written.assert_status(StatusCode::CREATED);
}
