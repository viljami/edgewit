//! Forwarding to a central OpenSearch (ADR 0129) from a cluster: the cluster manager sends, another goes on where it
//! was, and the central index ends as the cluster's own.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, SETTLE, central::Central};

const RULE: &str = "/_edgewit/_forward/up";

/// A cluster whose nodes know `central` as the target `central`.
async fn start(central: &Central) -> Cluster {
    start_as(central, "edge").await
}

/// The same, where nodes sign in there as `user`, in which `{name}` is the node's name.
async fn start_as(central: &Central, user: &str) -> Cluster {
    let url = format!("http://{}", central.address);
    Cluster::start_with(|_| {
        let variable = |field: &str| format!("EDGEWIT_FORWARD__TARGETS__CENTRAL__{field}");
        vec![
            (variable("URL"), url),
            (variable("USERNAME"), user.to_owned()),
            (variable("PASSWORD"), "changeme".to_owned()),
        ]
    })
    .await
}

impl Cluster {
    async fn must(&self, at: usize, method: Method, path: &str, body: Option<&Value>) {
        let body = body.map(Value::to_string);
        let (status, answer) = self.call(at, method, path, body.as_deref()).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
    }

    /// The documents of `index`, by id.
    async fn documents(&self, at: usize, index: &str) -> BTreeMap<String, Value> {
        self.must(at, Method::POST, &format!("/{index}/_refresh"), None)
            .await;
        let found = self.get(at, &format!("/{index}/_search?size=10000")).await;
        assert_eq!(found["_shards"]["failed"], 0, "{found}");
        found["hits"]["hits"]
            .as_array()
            .expect("hits")
            .iter()
            .map(|hit| {
                let id = hit["_id"].as_str().expect("an id").to_owned();
                (id, hit["_source"].clone())
            })
            .collect()
    }

    /// Waits until `central` has in `there` what this cluster has in `here`.
    async fn arrived(&self, at: usize, here: &str, central: &Central, there: &str) {
        let documents = self.documents(at, here).await;
        let started = std::time::Instant::now();
        while central.documents(there) != documents {
            assert!(
                started.elapsed() < SETTLE,
                "{} of {} documents arrived: {}",
                central.documents(there).len(),
                documents.len(),
                self.get(at, RULE).await
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn forwarding_goes_on_when_the_manager_and_a_primary_die() {
    let central = Central::start().await;
    let mut cluster = start(&central).await;
    let at = cluster.node("c1");
    let settings = json!({"settings": {"number_of_shards": 3, "number_of_replicas": 1, "refresh_interval": "100ms",
        "unassigned": {"node_left": {"delayed_timeout": "0"}}}});
    cluster
        .must(at, Method::PUT, "/logs-1", Some(&settings))
        .await;
    cluster
        .get(at, "/_cluster/health?wait_for_status=green&timeout=30s")
        .await;
    let rule = json!({"index": "logs-*", "target": "central", "target_index": "site7-{index}"});
    cluster.must(at, Method::PUT, RULE, Some(&rule)).await;

    // Each of 20 documents is written over and over, and sometimes deleted, while the manager is killed.
    let manager = cluster.manager(at).await;
    let manager = cluster.node(&manager);
    for round in 0..60 {
        if round == 20 {
            cluster.stop(manager).await;
        }
        for id in 0..20 {
            let path = format!("/logs-1/_doc/{id}");
            // A write that fails while the cluster has no primary is written again, as a client would.
            for attempt in 0.. {
                let (method, body) = if (round + id) % 7 == 0 {
                    (Method::DELETE, None)
                } else {
                    (Method::PUT, Some(json!({"round": round}).to_string()))
                };
                let sent = cluster.try_call(at, method, &path, body.as_deref()).await;
                let done = sent.is_ok_and(|(status, _)| {
                    status.is_success() || status == StatusCode::NOT_FOUND
                });
                if done {
                    break;
                }
                assert!(attempt < 300, "{path} was not written");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    cluster
        .arrived(at, "logs-1", &central, "site7-logs-1")
        .await;
    let status = cluster
        .wait(at, RULE, |rule| {
            rule["status"] == "running" && rule["lag"] == 0
        })
        .await;
    assert_eq!(status["indices"][0]["target_index"], "site7-logs-1");

    // An index created later joins the rule.
    cluster.restart(manager);
    cluster
        .must(at, Method::PUT, "/logs-2/_doc/a", Some(&json!({"n": 1})))
        .await;
    cluster
        .arrived(at, "logs-2", &central, "site7-logs-2")
        .await;
}

/// The other nodes know the rule too, but leave it to the manager. It sends a change again when it cannot tell whether
/// the last time counted, as when a slow node does not get its progress written (ADR 0129), but not each of them.
#[tokio::test(flavor = "multi_thread")]
async fn the_manager_alone_sends_the_changes() {
    let central = Central::start().await;
    let cluster = start_as(&central, "{name}").await;
    let at = cluster.node("c1");
    let before = cluster.manager(at).await;
    let rule = json!({"index": "logs", "target": "central"});
    cluster.must(at, Method::PUT, RULE, Some(&rule)).await;
    for n in 0..5 {
        let path = format!("/logs/_doc/{n}?refresh=true");
        let document = json!({"n": n});
        cluster.must(at, Method::PUT, &path, Some(&document)).await;
        cluster.arrived(at, "logs", &central, "logs").await;
    }
    let status = cluster
        .wait(at, RULE, |rule| rule["indices"][0]["sent"] == 5)
        .await;
    let after = cluster.manager(at).await;
    let managers = BTreeSet::from([before, after].map(|node| signed_in(&node)));
    let senders = central.senders();
    assert!(senders.is_subset(&managers), "{senders:?} of {managers:?}");
    let sent = central.operations();
    assert!((5..10).contains(&sent), "{sent} sent: {status}");
}

/// The `Authorization` of `user`.
fn signed_in(user: &str) -> String {
    format!("Basic {}", STANDARD.encode(format!("{user}:changeme")))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_sent_again_does_not_stop_the_rule() {
    let central = Central::start().await;
    central.lose_an_answer();
    let cluster = start(&central).await;
    let at = cluster.node("c1");
    let one = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}});
    cluster.must(at, Method::PUT, "/logs", Some(&one)).await;
    let write = json!({"n": 1});
    cluster
        .must(at, Method::PUT, "/logs/_doc/a", Some(&write))
        .await;
    cluster.must(at, Method::DELETE, "/logs/_doc/a", None).await;
    cluster
        .must(at, Method::PUT, "/logs/_doc/a?refresh=true", Some(&write))
        .await;

    let rule = json!({"index": "logs", "target": "central"});
    cluster.must(at, Method::PUT, RULE, Some(&rule)).await;
    let forwarded = cluster
        .wait(at, RULE, |rule| {
            rule["indices"][0]["sent"] == 1 || rule["status"] == "stopped"
        })
        .await;

    assert_eq!(forwarded["status"], "running", "{forwarded}");
    assert_eq!(
        central.documents("logs"),
        cluster.documents(at, "logs").await
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_waits_for_its_target_and_stops_at_a_document_it_refuses() {
    let central = Central::start().await;
    central.set_down(true);
    let cluster = start(&central).await;
    let at = cluster.node("c1");
    let one = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}});
    cluster.must(at, Method::PUT, "/logs", Some(&one)).await;
    let write = async |id: &str, body: Value| {
        let path = format!("/logs/_doc/{id}?refresh=true");
        cluster.must(at, Method::PUT, &path, Some(&body)).await;
    };
    write("a", json!({"n": 1})).await;
    let rule = json!({"index": "logs", "target": "central"});
    cluster.must(at, Method::PUT, RULE, Some(&rule)).await;

    let waiting = cluster
        .wait(at, RULE, |rule| rule["status"] == "retrying")
        .await;
    assert_eq!(
        waiting["indices"][0]["error"],
        json!({"type": "http_error", "reason": "the target answered HTTP 503"})
    );
    assert_eq!(waiting["lag"], 1, "{waiting}");
    central.set_down(false);
    cluster.arrived(at, "logs", &central, "logs").await;
    assert_eq!(
        central.authorization().as_deref(),
        Some("Basic ZWRnZTpjaGFuZ2VtZQ==")
    );

    write("b", json!({"bad": true})).await;
    let stopped = cluster
        .wait(at, RULE, |rule| rule["status"] == "stopped")
        .await;
    assert_eq!(
        stopped["indices"][0]["error"],
        json!({"type": "mapper_parsing_exception", "reason": "refused", "_id": "b"})
    );
    write("c", json!({"n": 3})).await;
    // Corrected, it goes on from there.
    write("b", json!({"n": 2})).await;
    let resume = format!("{RULE}/_resume");
    cluster.must(at, Method::POST, &resume, None).await;
    cluster.arrived(at, "logs", &central, "logs").await;

    // Told to skip, it leaves such a document out and says so.
    let skipping = json!({"index": "logs", "target": "central", "on_error": "skip"});
    cluster.must(at, Method::PUT, RULE, Some(&skipping)).await;
    write("d", json!({"bad": true})).await;
    write("e", json!({"n": 5})).await;
    let status = cluster
        .wait(at, RULE, |rule| {
            rule["indices"][0]["skipped"] == 1 && rule["lag"] == 0
        })
        .await;
    assert_eq!(status["status"], "running", "{status}");
    assert_eq!(status["indices"][0]["error"]["_id"], "d", "{status}");
    let ids: Vec<String> = central.documents("logs").into_keys().collect();
    assert_eq!(ids, ["a", "b", "c", "e"]);

    // Paused, it sends nothing; deleted, it is gone.
    cluster
        .must(at, Method::POST, &format!("{RULE}/_pause"), None)
        .await;
    write("f", json!({"n": 6})).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!central.documents("logs").contains_key("f"));
    assert_eq!(cluster.get(at, RULE).await["status"], "paused");
    cluster.must(at, Method::DELETE, RULE, None).await;
    let (status, gone) = cluster.call(at, Method::GET, RULE, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(gone["error"]["type"], "resource_not_found_exception");
    assert_eq!(gone["error"]["reason"], "no forwarding rule [up]");
    let all = cluster.get(at, "/_edgewit/_forward").await;
    assert_eq!(all, json!({"forwards": []}));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_needs_a_configured_target() {
    let central = Central::start().await;
    let cluster = start(&central).await;
    let at = cluster.node("c1");
    let rule = r#"{"index": "logs", "target": "elsewhere"}"#;
    let (status, refused) = cluster.call(at, Method::PUT, RULE, Some(rule)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(
        refused["error"]["reason"],
        "no target [elsewhere] is configured: set forward.targets.elsewhere.url"
    );
}
