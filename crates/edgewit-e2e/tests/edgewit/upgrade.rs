//! A loaded cluster of the previous release becomes a cluster of this one, node by node, as the guide "Upgrading a
//! cluster" describes: no acknowledged write is lost, searches fail no longer than a failover takes, and everything
//! the previous release stored is read by both releases while they run side by side.

mod stored;
mod streams;

use std::time::Duration;

use edgewit_e2e::{edgewit_image, previous_image};

use crate::cluster::{
    load::{Load, Record},
    nodes::Cluster,
    written::{self, WRITTEN},
};
use stored::Stored;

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
    written::check(&api, &record).await;
    stored.check(&api, 0).await;

    // The second node is not stopped but killed: the new release then replays the write-ahead log of the old one.
    for (at, kill) in [(0, false), (1, true), (2, false)] {
        let round = u64::try_from(at).unwrap_or_default() + 2;
        let load = Load::start(&api, &WRITTEN, &record, round);
        tokio::time::sleep(Duration::from_secs(1)).await;
        cluster.replace(at, &edgewit_image(), kill).await;
        cluster.wait_until_green().await;
        load.stop().await;
        written::check(&api, &record).await;
        stored.check(&api, at).await;
    }
    streams::create(&api).await;
    cluster.crash(1).await;
    cluster.wait_until_green().await;
    streams::check(&api).await;
}
