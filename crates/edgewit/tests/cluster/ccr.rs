//! Cross-cluster replication (ADR 0087): a follower index pulls its leader index from a remote cluster's change feed.
//! The cluster replicates from itself, through the remote `self` set to the node that holds the leader's primary:
//! the follower gets the leader's documents, its later writes and deletes, and refuses writes of its own until the
//! replication stops.

use std::{net::TcpListener, time::Duration};

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

const LEADER: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":0},
    "mappings":{"properties":{"n":{"type":"long"}}}}"#;

impl Cluster {
    /// The transport address of the node holding `index`'s only primary.
    async fn primary_transport(&self, at: usize, index: &str) -> String {
        let rows = self
            .wait(at, &format!("/_cat/shards/{index}?format=json"), |rows| {
                rows[0]["state"] == "STARTED"
            })
            .await;
        let name = rows[0]["node"].as_str().expect("a node name");
        format!("127.0.0.1:{}", self.nodes[self.node(name)].transport)
    }

    async fn send(&self, at: usize, method: Method, path: &str, body: &str) -> Value {
        let (status, answer) = self.call(at, method, path, Some(body)).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    /// Waits until `copy` counts `count` documents.
    async fn follower_count(&self, at: usize, count: u64) {
        self.wait(at, "/copy/_count", |answer| answer["count"] == count)
            .await;
    }
}

impl Cluster {
    /// `follower_stats` and `leader_stats` count the ten documents `copy` read from `leader` (ADR 0090).
    async fn counted_ten(&self, at: usize) {
        let followed = self
            .wait(at, "/_plugins/_replication/follower_stats", |stats| {
                stats["index_stats"]["copy"]["operations_written"] == 10
            })
            .await;
        assert_eq!(followed["num_syncing_indices"], 1, "{followed}");
        let read = followed["index_stats"]["copy"]["operations_read"].as_u64();
        assert!(read >= Some(10), "{followed}");
        let led = self.get(at, "/_plugins/_replication/leader_stats").await;
        assert_eq!(led["num_replicated_indices"], 1, "{led}");
        let served = led["index_stats"]["leader"]["operations_read"].as_u64();
        assert!(served >= Some(10), "{led}");
    }

    /// Creates `leader` with ten documents, names this cluster's node holding its primary as the remote `self`, and
    /// starts `copy` following `self:leader`: the status once it syncs.
    async fn following(&self, at: usize) -> Value {
        self.send(at, Method::PUT, "/leader", LEADER).await;
        let docs: Vec<String> = (0..10)
            .map(|n| {
                format!(
                    "{}\n{}\n",
                    json!({"index": {"_id": n.to_string()}}),
                    json!({"n": n})
                )
            })
            .collect();
        let docs = docs.concat();
        self.send(at, Method::POST, "/leader/_bulk?refresh=true", &docs)
            .await;
        let seed = self.primary_transport(at, "leader").await;
        let settings = json!({"persistent": {"cluster.remote.self.seeds": [seed]}}).to_string();
        self.send(at, Method::PUT, "/_cluster/settings", &settings)
            .await;
        let start = r#"{"leader_alias":"self","leader_index":"leader"}"#;
        let started = self
            .send(at, Method::PUT, "/_plugins/_replication/copy/_start", start)
            .await;
        assert_eq!(started, json!({"acknowledged": true}));
        self.wait(at, "/_plugins/_replication/copy/_status", |status| {
            status["status"] == "SYNCING"
        })
        .await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_follower_index_replays_its_leader() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let status = cluster.following(at).await;
    assert_eq!(
        (
            &status["leader_alias"],
            &status["leader_index"],
            &status["follower_index"]
        ),
        (&json!("self"), &json!("leader"), &json!("copy")),
        "{status}"
    );
    cluster.follower_count(at, 10).await;
    cluster.counted_ten(at).await;
    let settings = cluster.get(at, "/copy/_settings").await;
    assert_eq!(
        settings["copy"]["settings"]["index"]["plugins"]["replication"]["follower"]["leader_index"],
        "leader"
    );

    // The follower refuses writes of its own.
    let (status, refused) = cluster
        .call(at, Method::PUT, "/copy/_doc/x", Some(r#"{"n":1}"#))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"]["type"], "cluster_block_exception");

    // The leader's later writes and deletes reach it.
    cluster
        .send(
            at,
            Method::PUT,
            "/leader/_doc/10?refresh=true",
            r#"{"n":10}"#,
        )
        .await;
    cluster
        .send(at, Method::DELETE, "/leader/_doc/0?refresh=true", "")
        .await;
    cluster
        .wait(at, "/copy/_search?q=n:10", |answer| {
            answer["hits"]["total"]["value"] == 1
        })
        .await;
    cluster
        .wait(at, "/copy/_count?q=n:0", |answer| answer["count"] == 0)
        .await;
    cluster.follower_count(at, 10).await;

    // Paused, it stays behind; resumed, it catches up.
    let paused = cluster
        .send(at, Method::POST, "/_plugins/_replication/copy/_pause", "{}")
        .await;
    assert_eq!(paused, json!({"acknowledged": true}));
    let (status, again) = cluster
        .call(
            at,
            Method::POST,
            "/_plugins/_replication/copy/_pause",
            Some("{}"),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{again}");
    assert_eq!(again["error"]["reason"], "Index copy is already paused");
    let status = cluster.get(at, "/_plugins/_replication/copy/_status").await;
    assert_eq!(status["status"], "PAUSED", "{status}");
    cluster
        .send(
            at,
            Method::POST,
            "/_plugins/_replication/copy/_resume",
            "{}",
        )
        .await;
    cluster
        .send(
            at,
            Method::PUT,
            "/leader/_doc/11?refresh=true",
            r#"{"n":11}"#,
        )
        .await;
    cluster.follower_count(at, 11).await;

    // Stopped, it is an ordinary index.
    cluster
        .send(at, Method::POST, "/_plugins/_replication/copy/_stop", "{}")
        .await;
    let status = cluster.get(at, "/_plugins/_replication/copy/_status").await;
    assert_eq!(status, json!({"status": "REPLICATION NOT IN PROGRESS"}));
    let (status, written) = cluster
        .call(at, Method::PUT, "/copy/_doc/x", Some(r#"{"n":1}"#))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{written}");
}

#[tokio::test(flavor = "multi_thread")]
async fn start_refuses_what_the_plugin_refuses() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let (status, missing) = cluster
        .call(
            at,
            Method::PUT,
            "/_plugins/_replication/copy/_start",
            Some(r#"{"leader_alias":"self"}"#),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    assert_eq!(
        missing["error"]["reason"],
        "Validation Failed: 1: Mandatory params [leader_index] are missing for the request;"
    );
    let (status, unknown) = cluster
        .call(
            at,
            Method::PUT,
            "/_plugins/_replication/copy/_start",
            Some(r#"{"leader_alias":"nowhere","leader_index":"leader"}"#),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{unknown}");
    assert_eq!(unknown["error"]["type"], "no_such_remote_cluster_exception");
    let (status, idle) = cluster
        .call(
            at,
            Method::POST,
            "/_plugins/_replication/copy/_pause",
            Some("{}"),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{idle}");
    assert_eq!(
        idle["error"]["reason"],
        "No replication in progress for index:copy"
    );
}

/// A leader of three shards on three nodes, reached through the coordinating-only node, which holds none of them:
/// each shard is read from its primary (ADR 0088).
#[tokio::test(flavor = "multi_thread")]
async fn a_leader_spread_over_nodes_is_followed_whole() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(super::LOGS).await;
    let feed = cluster.get(at, "/_edgewit/logs/_changes").await;
    assert_eq!(feed["changes"].as_array().map(Vec::len), Some(10), "{feed}");
    let seed = format!("127.0.0.1:{}", cluster.nodes[at].transport);
    let settings = json!({"persistent": {"cluster.remote.self.seeds": [seed]}}).to_string();
    cluster
        .send(at, Method::PUT, "/_cluster/settings", &settings)
        .await;
    let start = r#"{"leader_alias":"self","leader_index":"logs"}"#;
    cluster
        .send(at, Method::PUT, "/_plugins/_replication/copy/_start", start)
        .await;
    cluster
        .wait(at, "/_plugins/_replication/copy/_status", |status| {
            status["status"] == "SYNCING"
        })
        .await;
    cluster.follower_count(at, 10).await;
}

/// An auto-follow rule starts a follower, named by its `follower_index_pattern`, for each leader index its pattern
/// matches (ADR 0089); `autofollow_stats` counts it, and removing the rule leaves the follower running.
#[tokio::test(flavor = "multi_thread")]
async fn an_auto_follow_rule_follows_the_indices_it_matches() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    cluster.send(at, Method::PUT, "/leader-1", LEADER).await;
    cluster
        .send(
            at,
            Method::PUT,
            "/leader-1/_doc/1?refresh=true",
            r#"{"n":1}"#,
        )
        .await;
    let seed = format!("127.0.0.1:{}", cluster.nodes[at].transport);
    let settings = json!({"persistent": {"cluster.remote.self.seeds": [seed]}}).to_string();
    cluster
        .send(at, Method::PUT, "/_cluster/settings", &settings)
        .await;
    let (status, missing) = cluster
        .call(
            at,
            Method::POST,
            "/_plugins/_replication/_autofollow",
            Some(r#"{"leader_alias":"self","name":"leaders"}"#),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    assert_eq!(
        missing["error"]["reason"],
        "Validation Failed: 1: Missing pattern;"
    );
    let rule = r#"{"leader_alias":"self","name":"leaders","pattern":"leader-*",
        "follower_index_pattern":"copy-{{leader_index}}"}"#;
    let added = cluster
        .send(at, Method::POST, "/_plugins/_replication/_autofollow", rule)
        .await;
    assert_eq!(added, json!({"acknowledged": true}));
    let (status, again) = cluster
        .call(
            at,
            Method::POST,
            "/_plugins/_replication/_autofollow",
            Some(rule),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{again}");

    cluster
        .wait(
            at,
            "/_plugins/_replication/copy-leader-1/_status",
            |status| status["status"] == "SYNCING",
        )
        .await;
    cluster
        .wait(at, "/copy-leader-1/_count", |answer| answer["count"] == 1)
        .await;
    let counted = cluster
        .get(at, "/_plugins/_replication/autofollow_stats")
        .await;
    assert_eq!(counted["num_success_start_replication"], 1, "{counted}");
    assert_eq!(
        counted["autofollow_stats"][0]["name"], "leaders",
        "{counted}"
    );
    assert_eq!(
        counted["autofollow_stats"][0]["pattern"], "leader-*",
        "{counted}"
    );

    let removed = cluster
        .send(
            at,
            Method::DELETE,
            "/_plugins/_replication/_autofollow",
            r#"{"leader_alias":"self","name":"leaders"}"#,
        )
        .await;
    assert_eq!(removed, json!({"acknowledged": true}));
    let counted = cluster
        .get(at, "/_plugins/_replication/autofollow_stats")
        .await;
    assert_eq!(counted["autofollow_stats"], json!([]), "{counted}");
    let status = cluster
        .get(at, "/_plugins/_replication/copy-leader-1/_status")
        .await;
    assert_eq!(status["status"], "SYNCING", "{status}");
}

/// A document is stored as it was sent, line breaks included. In the follower's `_bulk` such a break would end the
/// document early, and what follows it would be read as an action on any index.
#[tokio::test(flavor = "multi_thread")]
async fn a_document_with_line_breaks_is_replayed_as_one_document() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    cluster.following(at).await;
    cluster
        .send(at, Method::PUT, "/private/_doc/1", r#"{"n":1}"#)
        .await;

    let action = "\r\n{\"delete\":{\"_index\":\"private\",\"_id\":\"1\"}}\r\n";
    for (path, document) in [
        ("/leader/_doc/10", action),
        ("/leader/_doc/11", "{\n  \"n\": 11\n}"),
    ] {
        cluster.send(at, Method::PUT, path, document).await;
    }

    cluster
        .wait(at, "/copy/_doc/11", |found| found["found"] == true)
        .await;
    let replayed = cluster.get(at, "/copy/_doc/10").await;
    assert_eq!(
        replayed["_source"],
        json!({"delete": {"_index": "private", "_id": "1"}})
    );
    let private = cluster.get(at, "/private/_doc/1").await;
    assert_eq!(private["found"], true, "{private}");
}

/// A remote cluster that takes a connection and never answers holds up only what asks it.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_remote_holds_up_no_other_change() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let silent = TcpListener::bind("127.0.0.1:0").expect("bind");
    let seed = silent.local_addr().expect("an address").to_string();
    let settings = json!({"persistent": {"cluster.remote.silent.seeds": [seed]}}).to_string();
    cluster
        .send(at, Method::PUT, "/_cluster/settings", &settings)
        .await;
    let start = r#"{"leader_alias":"silent","leader_index":"leader"}"#;
    let following = cluster.call(
        at,
        Method::PUT,
        "/_plugins/_replication/copy/_start",
        Some(start),
    );
    let creating = async {
        // Once the remote has been asked.
        silent.set_nonblocking(true).expect("nonblocking");
        let _open = loop {
            match silent.accept() {
                Ok(connection) => break connection,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        let created = cluster.send(at, Method::PUT, "/other", LEADER);
        tokio::time::timeout(Duration::from_secs(20), created).await
    };
    tokio::select! {
        (status, answer) = following => panic!("the silent remote answered: {status} {answer}"),
        created = creating => assert!(created.is_ok(), "another index waited for the remote"),
    }
}

/// The settings a follower has of its own (ADR 0406): given when it starts, replaced by `_update`, and gone back to the
/// leader's when an update leaves them out.
#[tokio::test(flavor = "multi_thread")]
async fn a_follower_has_settings_of_its_own() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let leader = r#"{"settings":{"number_of_shards":1,"number_of_replicas":0,"refresh_interval":"7s",
        "analysis":{"analyzer":{"shout":{"type":"custom","tokenizer":"keyword","filter":["uppercase"]}}}},
        "mappings":{"properties":{"t":{"type":"text","analyzer":"shout"}}}}"#;
    cluster.send(at, Method::PUT, "/leader", leader).await;
    let seed = cluster.primary_transport(at, "leader").await;
    let remote = json!({"persistent": {"cluster.remote.self.seeds": [seed]}}).to_string();
    cluster
        .send(at, Method::PUT, "/_cluster/settings", &remote)
        .await;
    let update = "/_plugins/_replication/copy/_update";
    let change = r#"{"index.number_of_replicas":1}"#;
    let (status, refused) = cluster.call(at, Method::PUT, update, Some(change)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(
        refused["error"]["reason"],
        "No replication in progress for index:copy"
    );

    let start = r#"{"leader_alias":"self","leader_index":"leader",
        "settings":{"index.refresh_interval":"3s","index.max_result_window":50}}"#;
    cluster
        .send(at, Method::PUT, "/_plugins/_replication/copy/_start", start)
        .await;
    let settings = async |names: [&str; 3]| {
        let answer = cluster.get(at, "/copy/_settings?flat_settings=true").await;
        names.map(|name| answer["copy"]["settings"][name].clone())
    };
    let names = [
        "index.refresh_interval",
        "index.max_result_window",
        "index.number_of_replicas",
    ];
    assert_eq!(
        settings(names).await,
        [json!("3s"), json!("50"), json!("0")]
    );

    let other = cluster.node("n1");
    let changed = cluster.send(other, Method::PUT, update, change).await;
    assert_eq!(changed, json!({"acknowledged": true}));
    assert_eq!(
        settings(names).await,
        [json!("7s"), Value::Null, json!("1")]
    );

    let (status, refused) = cluster
        .call(at, Method::PUT, update, Some(r#"{"number_of_shards":3}"#))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let status = cluster.get(at, "/_plugins/_replication/copy/_status").await;
    assert_ne!(status["status"], "PAUSED", "{status}");
}
