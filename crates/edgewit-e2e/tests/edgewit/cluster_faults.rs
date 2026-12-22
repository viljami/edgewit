//! What breaks under a cluster in use: a node cut off from the others, a slow disk, a node killed during a bulk, and
//! clocks that are wrong. After each, no acknowledged write is missing from any copy, and the cluster is green.

use std::time::{Duration, Instant};

use chrono::Utc;
use edgewit_e2e::edgewit_image;
use reqwest::Method;
use serde_json::json;
use tokio::time::sleep;

use crate::cluster::{
    faults::Faults,
    load::{Load, Record},
    nodes::{Cluster, NAMES},
    written::{self, WRITTEN},
};

/// The written indexes whose shards all have a replica, so they stay writable without any one node.
const REPLICATED: [&str; 2] = ["orders", "events"];

/// The index only the cut-off node is asked to write to.
const TO_THE_CUT_OFF: &str = "to-the-cut-off";

/// Longer than the cluster takes to count a silent node as gone and to replace a primary it held.
const LONG_ENOUGH_TO_FAIL_OVER: Duration = Duration::from_secs(15);

/// How much longer each sync of a slow disk takes.
const SLOW: Duration = Duration::from_millis(50);

/// The nodes read their faults ten times a second.
const TAKES_EFFECT: Duration = Duration::from_millis(500);

/// How many seconds the wall clock of node `at` is ahead of this machine's.
async fn ahead(cluster: &Cluster, at: usize) -> i64 {
    let path = "/_cat/health?format=json&h=epoch";
    let health = cluster.api.ok(at, Method::GET, path, None).await;
    let epoch = health[0]["epoch"]
        .as_str()
        .and_then(|epoch| epoch.parse::<i64>().ok());
    epoch.expect("an epoch") - Utc::now().timestamp()
}

/// Writes to node `at`, which is cut off, and returns the ids it acknowledged. The wait is longer than a primary takes
/// to give up on its replica (30 s) and then on the cluster manager (30 s): that is when it answers.
async fn write_to_the_cut_off(cluster: &Cluster, at: usize) -> Vec<String> {
    let api = cluster.api.waiting(Duration::from_secs(70));
    let writes: Vec<_> = (0..12)
        .map(|n| {
            let api = api.clone();
            tokio::spawn(async move {
                let id = n.to_string();
                let path = format!("/{TO_THE_CUT_OFF}/_doc/{id}");
                let answer = api
                    .send(at, Method::PUT, &path, Some(&json!({"n": n})))
                    .await;
                let acknowledged = answer.is_ok_and(|(status, _)| status.is_success());
                acknowledged.then_some(id)
            })
        })
        .collect();
    let mut acknowledged = Vec::new();
    for write in writes {
        acknowledged.extend(write.await.expect("a write"));
    }
    acknowledged
}

/// The cluster manager is cut off while it still answers clients, who go on writing to it: what it can no longer
/// replicate it must not acknowledge, however long the client waits for the answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_cluster_manager_cut_off_from_the_others_loses_no_acknowledged_write() {
    let cluster = Cluster::start(&edgewit_image()).await;
    let record = Record::default();
    written::create(&cluster.api, &REPLICATED).await;
    // With as many primaries as nodes, the cut-off one holds a primary.
    let copies = json!({"mappings": written::mappings(),
        "settings": {"number_of_shards": 3, "number_of_replicas": 1}});
    let index = format!("/{TO_THE_CUT_OFF}");
    cluster.api.ok(0, Method::PUT, &index, Some(&copies)).await;
    cluster.wait_until_green().await;
    let load = Load::start(&cluster.api, &REPLICATED, &record, 1);
    sleep(Duration::from_secs(1)).await;

    let manager = cluster.manager(0).await;
    cluster.isolate(manager).await;
    let acknowledged = write_to_the_cut_off(&cluster, manager).await;
    let elected = cluster.manager((manager + 1) % NAMES.len()).await;
    cluster.reconnect(manager).await;

    assert_ne!(elected, manager, "the others elect a manager of their own");
    cluster.wait_until_green().await;
    load.stop().await;
    written::check(&cluster.api, &record).await;
    for id in acknowledged {
        let path = format!("{index}/_doc/{id}");
        cluster.api.ok(manager, Method::GET, &path, None).await;
    }
}

/// Every sync takes one node 50 ms longer, as on a worn SD card: slow, but not gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_with_a_slow_disk_loses_no_acknowledged_write() {
    let cluster = Cluster::start_with(&edgewit_image(), Some(Faults::new())).await;
    let record = Record::default();
    written::create(&cluster.api, &WRITTEN).await;
    cluster.wait_until_green().await;
    let manager = cluster.manager(0).await;

    cluster.faults().slow_disk(manager, SLOW);
    sleep(TAKES_EFFECT).await;
    let started = Instant::now();
    let path = "/on-every-node";
    let replicas = json!({"settings": {"number_of_replicas": 2}});
    cluster
        .api
        .ok(manager, Method::PUT, path, Some(&replicas))
        .await;
    assert!(started.elapsed() >= SLOW, "the disk is not slow");
    // The first write also adds the field to the mapping, so the second shows the write itself waiting for the disk.
    cluster.wait_until_green().await;
    let (document, write) = ("/on-every-node/_doc/1", json!({"n": 1}));
    let put = || cluster.api.ok(manager, Method::PUT, document, Some(&write));
    put().await;
    let started = Instant::now();
    put().await;
    assert!(
        started.elapsed() >= SLOW,
        "a write does not wait for the disk"
    );
    let load = Load::start(&cluster.api, &WRITTEN, &record, 1);
    sleep(LONG_ENOUGH_TO_FAIL_OVER).await;
    load.stop().await;
    cluster.faults().slow_disk(manager, Duration::ZERO);

    cluster.wait_until_green().await;
    written::check(&cluster.api, &record).await;
}

/// Each node in turn is killed while bulks are on their way to it, through it and from it.
#[tokio::test(flavor = "multi_thread")]
async fn nodes_killed_during_a_bulk_lose_no_acknowledged_write() {
    let cluster = Cluster::start(&edgewit_image()).await;
    let record = Record::default();
    written::create(&cluster.api, &WRITTEN).await;
    cluster.wait_until_green().await;
    let load = Load::start_bulk(&cluster.api, &WRITTEN, &record, 1);

    for at in 0..NAMES.len() {
        sleep(Duration::from_secs(1)).await;
        cluster.crash(at).await;
        cluster.wait_until_green().await;
    }

    load.stop().await;
    written::check(&cluster.api, &record).await;
}

/// The manager's clock jumps an hour ahead and another node's an hour back, then a node is killed, and then the
/// clocks jump back to the right time.
#[tokio::test(flavor = "multi_thread")]
async fn wrong_clocks_lose_no_acknowledged_write() {
    let cluster = Cluster::start_with(&edgewit_image(), Some(Faults::new())).await;
    let record = Record::default();
    written::create(&cluster.api, &WRITTEN).await;
    cluster.wait_until_green().await;
    let load = Load::start(&cluster.api, &WRITTEN, &record, 1);
    let manager = cluster.manager(0).await;
    let (behind, right) = ((manager + 1) % NAMES.len(), (manager + 2) % NAMES.len());

    cluster.faults().skew_clock(manager, 3600);
    cluster.faults().skew_clock(behind, -3600);
    sleep(TAKES_EFFECT).await;
    assert!((3595..3605).contains(&ahead(&cluster, manager).await));
    assert!((-3605..-3595).contains(&ahead(&cluster, behind).await));
    sleep(Duration::from_secs(3)).await;
    cluster.wait_until_green().await;
    cluster.crash(right).await;
    cluster.wait_until_green().await;
    for at in [manager, behind] {
        cluster.faults().skew_clock(at, 0);
    }
    sleep(Duration::from_secs(3)).await;

    cluster.wait_until_green().await;
    load.stop().await;
    written::check(&cluster.api, &record).await;
}
