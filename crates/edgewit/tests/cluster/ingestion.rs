//! Indices that read a stream in a cluster (ADR 0491): the primaries read, and a replica that takes over reads on.

use std::collections::BTreeSet;

use edgewit_testkit_kafka::Broker;
use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::Cluster;

const STATE: &str = "/logs/ingestion/_state";
const SHARDS: &str = "/_cat/shards/logs?format=json";

/// A cluster, and a broker with the topic `logs`.
struct World {
    cluster: Cluster,
    broker: Broker,
    /// The node that is asked, which holds no shard.
    at: usize,
}

impl World {
    async fn start(partitions: usize) -> Self {
        let cluster = Cluster::start().await;
        let at = cluster.node("c1");
        let broker = Broker::start();
        broker.topic("logs", partitions);
        Self {
            cluster,
            broker,
            at,
        }
    }

    /// Makes `logs`, which reads the topic from where it ends now, and waits until each shard knows where that is.
    async fn index(&self, shards: usize, replicas: usize) {
        let body = json!({"settings": {
            "index.number_of_shards": shards,
            "index.number_of_replicas": replicas,
            "index.replication.type": "SEGMENT",
            "index.unassigned.node_left.delayed_timeout": "0",
            "index.ingestion_source.type": "kafka",
            "index.ingestion_source.poll.timeout": "50",
            "index.ingestion_source.param.topic": "logs",
            "index.ingestion_source.param.bootstrap_servers": self.broker.address(),
        }});
        let body = body.to_string();
        let made = self.call(Method::PUT, "/logs", &body).await;
        assert_eq!(made["acknowledged"], true, "{made}");
        self.is_green().await;
        self.reads(shards).await;
    }

    async fn call(&self, method: Method, path: &str, body: &str) -> Value {
        let body = Some(body).filter(|body| !body.is_empty());
        let (status, answer) = self.cluster.call(self.at, method, path, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer
    }

    async fn is_green(&self) {
        let health = "/_cluster/health/logs";
        let is_green = |health: &Value| health["status"] == "green";
        self.cluster.wait(self.at, health, is_green).await;
    }

    /// Waits until `shards` shards read.
    async fn reads(&self, shards: usize) -> Value {
        let state = self.cluster.wait(self.at, STATE, |state| {
            let state = state["ingestion_state"]["logs"].as_array();
            state.is_some_and(|all| {
                let reading = all
                    .iter()
                    .filter(|shard| shard["poller_state"] == "POLLING");
                reading.count() == shards
            })
        });
        state.await["ingestion_state"]["logs"].clone()
    }

    /// Sends one message without an id for each of `numbers` to `partition`, one after the other.
    fn send(&self, partition: usize, numbers: std::ops::Range<u32>) {
        for n in numbers {
            let message = json!({"_source": {"n": n}}).to_string();
            self.broker.send("logs", partition, &[&message]);
        }
    }

    /// Waits until `logs` has a document for each of `numbers`, and says that it has no other.
    async fn has(&self, numbers: std::ops::Range<u32>) {
        let search = "/logs/_search?size=1000&_source=n";
        let found = |answer: &Value| -> Vec<u64> {
            let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
            hits.filter_map(|hit| hit["_source"]["n"].as_u64())
                .collect()
        };
        let all: BTreeSet<u64> = numbers.map(u64::from).collect();
        let answer = self.cluster.wait(self.at, search, |answer| {
            answer["_shards"]["failed"] == 0
                && found(answer).into_iter().collect::<BTreeSet<_>>() == all
        });
        assert_eq!(found(&answer.await).len(), all.len());
    }

    /// The node with the primary of shard 0.
    async fn primary(&self) -> usize {
        let rows = self.cluster.get(self.at, SHARDS).await;
        let mut rows = rows.as_array().unwrap().iter();
        let row = rows.find(|row| row["prirep"] == "p" && row["shard"] == "0");
        self.cluster.node(row.unwrap()["node"].as_str().unwrap())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_tells_what_the_primaries_read() {
    let world = World::start(3).await;
    world.send(0, 0..5);
    world.index(3, 1).await;
    for partition in 0..3_u32 {
        let from = 10 * partition;
        world.send(partition as usize, from..from + 10);
    }
    world.has(0..30).await;

    let state = world.reads(3).await;
    let rows = world.cluster.get(world.at, SHARDS).await;
    for (number, shard) in state.as_array().unwrap().iter().enumerate() {
        let number = number.to_string();
        let mut rows = rows.as_array().unwrap().iter();
        let row = rows.find(|row| row["prirep"] == "p" && row["shard"] == number.as_str());
        assert_eq!(shard["node"], row.unwrap()["node"], "{state}");
    }
    let answer = world.cluster.get(world.at, "/logs/_stats?level=shards");
    let shards = answer.await["indices"]["logs"]["shards"].clone();
    for number in ["0", "1", "2"] {
        let copies = shards[number].as_array().unwrap().iter();
        let read: Vec<&Value> = copies
            .filter_map(|copy| copy.get("polling_ingest_stats"))
            .map(|stats| &stats["message_processor_stats"]["total_processed_count"])
            .collect();
        assert_eq!(read, [&json!(10)], "{shards}");
    }
}

/// The replica is there from the start, or it is made once the shard has read for a while.
#[rstest]
#[case::from_the_start(1)]
#[case::later(0)]
#[tokio::test(flavor = "multi_thread")]
async fn a_replica_that_takes_over_reads_on(#[case] replicas: usize) {
    let mut world = World::start(1).await;
    // An index that does not know where it was would start at the end again.
    world.index(1, replicas).await;
    world.send(0, 0..100);
    world.has(0..100).await;
    if replicas == 0 {
        let more = r#"{"index.number_of_replicas": 1}"#;
        world.call(Method::PUT, "/logs/_settings", more).await;
        world.is_green().await;
    }

    let primary = world.primary().await;
    world.send(0, 100..150);
    world.cluster.stop(primary).await;
    world.send(0, 150..200);
    // The node that is asked has no shard, also before another one reads.
    let is_told = |state: &Value| {
        let shard = &state["ingestion_state"]["logs"][0];
        assert_ne!(shard["node"], "c1", "{state}");
        shard["poller_state"] == "POLLING"
    };
    world.cluster.wait(world.at, STATE, is_told).await;
    world.has(0..200).await;

    // The node that comes back does not read beside the other one.
    world.cluster.restart(primary);
    world.is_green().await;
    world.send(0, 200..210);
    world.has(0..210).await;
    assert_ne!(world.primary().await, primary);
    world.reads(1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_place_to_go_on_from_reaches_the_node_that_reads() {
    let world = World::start(1).await;
    world.send(0, 0..10);
    world.index(1, 1).await;
    let reset = json!({"reset_settings": [{"shard": 0, "mode": "offset", "value": "5"}]});
    let reset = reset.to_string();
    let resume = "/logs/ingestion/_resume";
    let refused = world.call(Method::POST, resume, &reset).await;
    assert_eq!(refused["shards_acknowledged"], false, "{refused}");

    world.call(Method::POST, "/logs/ingestion/_pause", "").await;
    let is_paused = |state: &Value| {
        let shard = &state["ingestion_state"]["logs"][0];
        shard["poller_paused"] == true && shard["poller_state"] == "PAUSED"
    };
    world.cluster.wait(world.at, STATE, is_paused).await;
    world.send(0, 10..12);
    let resumed = world.call(Method::POST, resume, &reset).await;
    assert_eq!(resumed["shards_acknowledged"], true, "{resumed}");
    world.has(5..12).await;
}
