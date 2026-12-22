//! Requests for the cluster manager while none is elected: they wait for one up to `cluster_manager_timeout`, then fail
//! as OpenSearch's do (issue 291).

use std::time::{Duration, Instant};

use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use tokio::process::Child;

use super::{Cluster, LOGS, spawn};

/// OpenSearch 3.10's answer once `cluster_manager_timeout` is over, recorded from a node that never found a manager.
fn not_discovered() -> (StatusCode, Value) {
    let kind = "cluster_manager_not_discovered_exception";
    let cause = json!({"type": kind, "reason": null});
    let body =
        json!({"error": {"root_cause": [cause], "type": kind, "reason": null}, "status": 503});
    (StatusCode::SERVICE_UNAVAILABLE, body)
}

fn acknowledged(index: &str) -> (StatusCode, Value) {
    let body = json!({"acknowledged": true, "shards_acknowledged": true, "index": index});
    (StatusCode::OK, body)
}

/// The nodes that elect a cluster manager.
const ELIGIBLE: [&str; 3] = ["n1", "n2", "n3"];

/// How long the nodes stay away in a test that starts them while a request waits.
const AWAY: Duration = Duration::from_secs(1);

/// `PUT /logs` on the coordinating node, which has no cluster manager until the nodes `starting` start, [`AWAY`] after
/// the request was sent.
async fn create_before_starting(
    cluster: &Cluster,
    starting: &[usize],
) -> ((StatusCode, Value), Vec<Child>) {
    let create = async {
        let sent = Instant::now();
        let created = cluster
            .call(cluster.node("c1"), Method::PUT, "/logs", Some(LOGS))
            .await;
        assert!(sent.elapsed() >= AWAY, "answered at once: {created:?}");
        created
    };
    let start = async {
        tokio::time::sleep(AWAY).await;
        starting
            .iter()
            .map(|at| {
                spawn(
                    &cluster.nodes[*at],
                    &cluster.seeds,
                    &cluster.name,
                    &cluster.env,
                )
            })
            .collect()
    };
    tokio::join!(create, start)
}

/// Stops two of the three nodes that elect a cluster manager, the manager among them.
async fn stop_the_majority(cluster: &mut Cluster) -> Vec<usize> {
    let follower = cluster.follower().await;
    let eligible = ELIGIBLE.map(|name| cluster.node(name));
    let majority: Vec<usize> = eligible.into_iter().filter(|at| *at != follower).collect();
    for at in &majority {
        cluster.stop(*at).await;
    }
    majority
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_waits_while_a_new_cluster_forms() {
    let mut cluster = Cluster::start().await;
    for at in 0..cluster.nodes.len() {
        cluster.stop(at).await;
        std::fs::remove_dir_all(&cluster.nodes[at].data_dir).expect("an empty node");
    }
    let coordinator = cluster.node("c1");
    cluster.restart(coordinator);
    cluster
        .wait(coordinator, "/", |answer| answer["name"] == "c1")
        .await;

    let eligible = ELIGIBLE.map(|name| cluster.node(name));
    let (created, _running) = create_before_starting(&cluster, &eligible).await;

    assert_eq!(created, acknowledged("logs"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_waits_while_too_few_nodes_are_up_to_elect_a_manager() {
    let mut cluster = Cluster::start().await;
    let majority = stop_the_majority(&mut cluster).await;

    let (created, _running) = create_before_starting(&cluster, &majority).await;

    assert_eq!(created, acknowledged("logs"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_right_after_the_manager_died_waits_for_the_next_one() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    let manager = cluster.node(&cluster.manager(coordinator).await);

    cluster.stop(manager).await;
    let created = cluster
        .call(coordinator, Method::PUT, "/logs", Some(LOGS))
        .await;

    assert_eq!(created, acknowledged("logs"));
}

/// The requests of one cluster without a manager, one test for all of them because each cluster takes seconds to form.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_manager_a_request_fails_once_its_timeout_is_over() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    stop_the_majority(&mut cluster).await;
    let second = Duration::from_secs(1);

    for (method, path, body, wait) in [
        (
            Method::PUT,
            "/logs?cluster_manager_timeout=1s",
            LOGS,
            second,
        ),
        (Method::PUT, "/logs?master_timeout=1s", LOGS, second),
        (
            Method::PUT,
            "/logs?cluster_manager_timeout=0",
            LOGS,
            Duration::ZERO,
        ),
        (
            Method::PUT,
            "/logs?cluster_manager_timeout=-1",
            LOGS,
            Duration::ZERO,
        ),
        (
            Method::DELETE,
            "/logs?cluster_manager_timeout=1s",
            "",
            second,
        ),
        (
            Method::GET,
            "/_cluster/pending_tasks?cluster_manager_timeout=1s",
            "",
            second,
        ),
    ] {
        let sent = Instant::now();
        let answer = cluster
            .call(coordinator, method.clone(), path, Some(body))
            .await;
        let took = sent.elapsed();

        assert_eq!(answer, not_discovered(), "{method} {path}");
        assert!(
            (wait..wait + 5 * second).contains(&took),
            "{method} {path} took {took:?}"
        );
    }
}

/// A waiting request holds nothing that another one needs.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_request_does_not_hold_up_others() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    stop_the_majority(&mut cluster).await;

    let waiting = cluster.call(
        coordinator,
        Method::PUT,
        "/logs?cluster_manager_timeout=5s",
        Some(LOGS),
    );
    let others = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let sent = Instant::now();
        let path = "/metrics?cluster_manager_timeout=1s";
        let refused = cluster
            .call(coordinator, Method::PUT, path, Some(LOGS))
            .await;
        cluster.get(coordinator, "/_cluster/health").await;
        (refused, sent.elapsed())
    };
    let (waited, (refused, took)) = tokio::join!(waiting, others);

    assert_eq!((waited, refused), (not_discovered(), not_discovered()));
    assert!(took < Duration::from_secs(4), "held up for {took:?}");
}

/// A new field needs the cluster manager to map it. Without one the write is not at fault, so the answer is one that
/// clients try again (issue 302).
#[rstest]
#[case::on_a_manager_that_cannot_commit(
    true,
    "the cluster did not accept the change: the cluster did not commit the change in time"
)]
#[case::on_a_node_without_a_manager(
    false,
    "blocked by: [SERVICE_UNAVAILABLE/2/no cluster-manager];"
)]
#[tokio::test(flavor = "multi_thread")]
async fn without_a_majority_a_write_with_a_new_field_can_be_tried_again(
    #[case] on_the_manager: bool,
    #[case] reason: &str,
) {
    let mut cluster = Cluster::start().await;
    let manager = cluster.manager(cluster.node("c1")).await;
    let name = ELIGIBLE
        .into_iter()
        .find(|name| (*name == manager) == on_the_manager)
        .expect("a node to write to");
    let node = cluster.node(name);
    // The node holds the shard itself, so its writes need no other node.
    let index = json!({
        "settings": {"number_of_replicas": 0, "routing.allocation.require._name": name},
        "mappings": {"properties": {"n": {"type": "long"}}},
    });
    let created = cluster
        .call(node, Method::PUT, "/logs", Some(&index.to_string()))
        .await;
    assert_eq!(created, acknowledged("logs"));
    for other in ELIGIBLE.into_iter().filter(|other| *other != name) {
        cluster.stop(cluster.node(other)).await;
    }

    let blocked = json!({"type": "cluster_block_exception", "reason": reason});
    let mut error = blocked.clone();
    error["root_cause"] = json!([blocked]);
    let refused = cluster
        .call(
            node,
            Method::PUT,
            "/logs/_doc/1",
            Some(r#"{"new":"field"}"#),
        )
        .await;
    let body = json!({"error": error, "status": 503});
    assert_eq!(refused, (StatusCode::SERVICE_UNAVAILABLE, body));

    let bulk = "{\"index\":{\"_id\":\"1\"}}\n{\"new\":\"field\"}\n";
    let (_, answer) = cluster
        .call(node, Method::POST, "/logs/_bulk", Some(bulk))
        .await;
    let item = &answer["items"][0]["index"];
    assert_eq!(
        (&item["status"], &item["error"]),
        (&json!(503), &blocked),
        "{answer}"
    );
}
