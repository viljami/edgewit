//! A node that reads topics of a broker in the process.

use std::{
    ops::Deref,
    sync::Arc,
    time::{Duration, Instant},
};

use axum_test::TestServer;
use edgewit::{app_with, ingestion::readers, node::Node};
use edgewit_core::{catalog::Catalog, engine::Engine, ingestion::Next};
use edgewit_testkit_kafka::Broker;
use rstest::fixture;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::runtime::Runtime;

/// The longest that a test waits for something to come true.
const PATIENCE: Duration = Duration::from_secs(20);

pub struct World {
    server: TestServer,
    pub engine: Arc<Engine>,
    pub broker: Broker,
    /// What the readers run on.
    readers: Option<Runtime>,
    dir: TempDir,
}

impl Drop for World {
    fn drop(&mut self) {
        // One that is dropped waits, which a test may not.
        if let Some(readers) = self.readers.take() {
            readers.shutdown_background();
        }
    }
}

impl Deref for World {
    type Target = TestServer;

    fn deref(&self) -> &TestServer {
        &self.server
    }
}

/// Starts a node on `dir`, with its readers.
fn node(dir: &TempDir) -> (TestServer, Arc<Engine>, Option<Runtime>) {
    let catalog = Catalog::open(dir.path()).unwrap();
    let engine = Arc::new(Engine::new(Arc::new(catalog), dir.path(), 15 << 20));
    engine.recover().unwrap();
    let node = Arc::new(Node::default());
    let app = app_with(Arc::clone(&engine), Arc::clone(&node));
    let runtime = Runtime::new().unwrap();
    runtime.spawn(readers::run(Arc::clone(&engine), node, None));
    (TestServer::new(app), engine, Some(runtime))
}

/// A node beside a broker with the topic `t` of one partition.
#[fixture]
pub async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let (server, engine, readers) = node(&dir);
    let broker = Broker::start();
    broker.topic("t", 1);
    World {
        server,
        engine,
        broker,
        readers,
        dir,
    }
}

impl World {
    /// Makes the index `name`, which reads the topic `t` from its start in short waits, with `settings` besides.
    pub async fn index(&self, name: &str, settings: Value) {
        let mut all = json!({
            "index.ingestion_source.type": "kafka",
            "index.ingestion_source.param.topic": "t",
            "index.ingestion_source.param.bootstrap_servers": self.broker.address(),
        });
        let more = settings.as_object().unwrap().clone();
        all.as_object_mut().unwrap().extend(more);
        self.reader(name, all).await;
    }

    /// Makes the index `name`, which reads from the start of what `settings` say.
    pub async fn reader(&self, name: &str, settings: Value) {
        let mut all = json!({
            "index.number_of_replicas": 0,
            "index.replication.type": "SEGMENT",
            "index.ingestion_source.pointer.init.reset": "earliest",
            "index.ingestion_source.poll.timeout": "50",
        });
        let more = settings.as_object().unwrap().clone();
        all.as_object_mut().unwrap().extend(more);
        let mappings = json!({"properties": {"n": {"type": "long"}}});
        let body = json!({"settings": all, "mappings": mappings});
        self.server
            .put(&format!("/{name}"))
            .json(&body)
            .await
            .assert_status_ok();
    }

    /// The API of the node, whose requests need no body.
    pub fn server(&self) -> &TestServer {
        &self.server
    }

    /// Sends the documents `ids` to the topic `t`, each with the number 1.
    pub fn send(&self, ids: &[&str]) {
        let messages: Vec<String> = ids.iter().map(|id| document(id, 1)).collect();
        let messages: Vec<&str> = messages.iter().map(String::as_str).collect();
        self.broker.send("t", 0, &messages);
    }

    pub async fn read(&self, path: &str) -> Value {
        self.server.get(path).await.json()
    }

    pub async fn post(&self, path: &str, body: Value) -> Value {
        self.server.post(path).json(&body).await.json()
    }

    /// How many documents `index` has.
    pub async fn count(&self, index: &str) -> u64 {
        self.server.post(&format!("/{index}/_refresh")).await;
        let counted = self.read(&format!("/{index}/_count")).await;
        counted["count"].as_u64().unwrap_or_default()
    }

    /// The state of the shards of `index`.
    pub async fn shards(&self, index: &str) -> Value {
        let state = self.read(&format!("/{index}/ingestion/_state")).await;
        state["ingestion_state"][index].clone()
    }

    /// What the reader of the first shard of `index` counts.
    pub async fn stats(&self, index: &str) -> Value {
        let stats = self.read(&format!("/{index}/_stats?level=shards")).await;
        stats["indices"][index]["shards"]["0"][0]["polling_ingest_stats"].clone()
    }

    /// Waits until `index` has `count` documents.
    pub async fn has(&self, index: &str, count: u64) {
        let start = Instant::now();
        while self.count(index).await != count {
            let shards = self.shards(index).await;
            assert!(
                start.elapsed() < PATIENCE,
                "{}: {shards}",
                self.count(index).await
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until the first shard of `index` has `value` at `field` of its state.
    pub async fn is_at(&self, index: &str, field: &str, value: impl Into<Value>) {
        let value = value.into();
        let start = Instant::now();
        loop {
            let shards = self.shards(index).await;
            if shards[0][field] == value {
                return;
            }
            assert!(start.elapsed() < PATIENCE, "no {field} {value}: {shards}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until the counter at `pointer` of the first shard of `index` is at least `count`.
    pub async fn counts(&self, index: &str, pointer: &str, count: i64) {
        let start = Instant::now();
        loop {
            let stats = self.stats(index).await;
            if stats.pointer(pointer).and_then(Value::as_i64) >= Some(count) {
                return;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{pointer} below {count}: {stats}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until the first shard of `index` keeps that it is to read `offset` next.
    pub async fn kept(&self, index: &str, offset: i64) {
        self.keeps(index, &Next::Offset(offset)).await;
    }

    /// Waits until the first shard of `index` keeps that it is to read `next`.
    pub async fn keeps(&self, index: &str, next: &Next) {
        let start = Instant::now();
        loop {
            let meta = self.engine.catalog().get(index).unwrap();
            let kept = self.engine.position(&meta, 0).unwrap();
            if kept.as_ref().is_some_and(|position| position.next == *next) {
                return;
            }
            assert!(start.elapsed() < PATIENCE, "not {next:?}: {kept:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Stops the node at once, and starts another on its data.
    pub async fn restart(&mut self) {
        let old = Arc::downgrade(&self.engine);
        self.readers.take().unwrap().shutdown_background();
        let nowhere = tempfile::tempdir().unwrap();
        (self.server, self.engine, self.readers) = node(&nowhere);
        let start = Instant::now();
        while old.strong_count() > 0 {
            assert!(start.elapsed() < PATIENCE, "something of the node goes on");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.readers.take().unwrap().shutdown_background();
        (self.server, self.engine, self.readers) = node(&self.dir);
    }
}

/// A message that indexes the document `id` with the number `n`.
pub fn document(id: &str, n: i64) -> String {
    json!({"_id": id, "_source": {"n": n}}).to_string()
}
