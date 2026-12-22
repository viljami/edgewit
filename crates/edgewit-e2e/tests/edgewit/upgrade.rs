//! A loaded cluster of the previous release becomes a cluster of this one, node by node, as the guide "Upgrading a
//! cluster" describes: no acknowledged write is lost, searches fail no longer than a failover takes, and everything
//! the previous release stored is read by both releases while they run side by side.

mod load;
mod nodes;
mod stored;

use std::time::Duration;

use edgewit_e2e::{edgewit_image, previous_image};
use reqwest::Method;

use load::{Load, Record};
use nodes::{Api, Cluster, NAMES};
use stored::{Stored, assert_same, documents};

/// The indexes written to while the nodes are replaced: one replicates documents, one segments, and one has no
/// replicas, so what a killed node holds of it is only in that node's write-ahead log.
const WRITTEN: [&str; 3] = ["orders", "events", "journal"];

/// The kinds of copies `index` has.
fn copies(index: &str) -> &'static [&'static str] {
    if index == "journal" {
        &["_primary"]
    } else {
        &["_primary", "_replica"]
    }
}

/// Every copy of every written index holds exactly what the writers were told, read through every node.
async fn check_writes(api: &Api, record: &Record) {
    let record = record.lock().unwrap().clone();
    api.ok(0, Method::POST, "/_refresh", None).await;
    for index in WRITTEN {
        for (at, name) in NAMES.iter().enumerate() {
            for copy in copies(index) {
                let held = documents(api, at, index, copy).await;
                let what = format!("the {copy} copies of {index}, through {name}");
                assert_same(&held, &record[index], &what);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_loaded_cluster_is_upgraded_node_by_node() {
    let mut cluster = Cluster::start(&previous_image()).await;
    let api = cluster.api.clone();
    let stored = Stored::create(&api).await;
    let record = Record::default();
    let load = Load::start(&api, &WRITTEN, &record, 1);
    tokio::time::sleep(Duration::from_secs(2)).await;
    load.stop().await;
    cluster.wait_until_green().await;
    check_writes(&api, &record).await;
    stored.check(&api, 0).await;

    // The second node is not stopped but killed: the new release then replays the write-ahead log of the old one.
    for (at, kill) in [(0, false), (1, true), (2, false)] {
        let round = u64::try_from(at).unwrap_or_default() + 2;
        let load = Load::start(&api, &WRITTEN, &record, round);
        tokio::time::sleep(Duration::from_secs(1)).await;
        cluster.replace(at, &edgewit_image(), kill).await;
        cluster.wait_until_green().await;
        load.stop().await;
        check_writes(&api, &record).await;
        stored.check(&api, at).await;
    }
}
