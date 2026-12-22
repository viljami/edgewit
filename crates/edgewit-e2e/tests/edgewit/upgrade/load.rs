//! Writers and searchers that keep going while nodes are replaced, and the record of what the writers were told.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::nodes::Api;

const WRITERS: usize = 6;
const IDS_PER_WRITER: usize = 60;

/// How long searches may fail in a row, or one write may wait for its acknowledgement: noticing that a node is gone,
/// a failover, and the slowness of a CI runner.
const FAILOVER: Duration = Duration::from_secs(30);

/// Every document of an index, by id.
pub type Documents = BTreeMap<String, Value>;

/// What the writers were told, by index.
pub type Record = Arc<Mutex<BTreeMap<String, Documents>>>;

pub struct Load {
    stop: Arc<AtomicBool>,
    tasks: Vec<JoinHandle<u64>>,
}

impl Load {
    /// Writers and searchers on `indices`; `round` tells the documents of one load from those of the others.
    pub fn start(api: &Api, indices: &'static [&'static str], record: &Record, round: u64) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let mut tasks = Vec::new();
        for writer in 0..WRITERS {
            tasks.push(tokio::spawn(write(
                api.clone(),
                indices[writer % indices.len()],
                writer,
                round,
                Arc::clone(record),
                Arc::clone(&stop),
            )));
        }
        for searcher in 0..2 {
            tasks.push(tokio::spawn(search(
                api.clone(),
                indices.join(","),
                searcher,
                Arc::clone(&stop),
            )));
        }
        Self { stop, tasks }
    }

    /// Lets every request in flight end. Fails when a writer or searcher did, or did nothing.
    pub async fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for task in self.tasks {
            let done = task.await.expect("a writer or searcher failed");
            assert!(done > 10, "a writer or searcher did only {done} requests");
        }
    }
}

/// Indexes, overwrites and deletes its own ids one at a time, each until a node acknowledges it. An id whose write
/// took more than one try is not written again: a try given up on may still be applied later, and changes nothing then.
async fn write(
    api: Api,
    index: &'static str,
    writer: usize,
    round: u64,
    record: Record,
    stop: Arc<AtomicBool>,
) -> u64 {
    let mut ids: Vec<String> = (0..IDS_PER_WRITER)
        .map(|slot| format!("w{writer}-{slot}"))
        .collect();
    let mut done = 0;
    for slot in (0..IDS_PER_WRITER).cycle() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        done += 1;
        let n = round * 1_000_000 + done;
        let id = ids[slot].clone();
        let team = if done % 2 == 0 { "ops" } else { "dev" };
        let document = (done % 7 != 0).then(|| json!({"team": team, "n": n}));
        let method = document.as_ref().map_or(Method::DELETE, |_| Method::PUT);
        let path = format!("/{index}/_doc/{id}");
        let started = Instant::now();
        let mut at = writer;
        loop {
            let answer = api.send(at, method.clone(), &path, document.as_ref()).await;
            match &answer {
                Ok((status, _)) if status.is_success() => break,
                Ok((StatusCode::NOT_FOUND, body)) if body["result"] == "not_found" => break,
                Ok((status, _)) if status.is_server_error() => {}
                Err(_) => {}
                Ok(refused) => panic!("{method} {path}: {refused:?}"),
            }
            assert!(
                started.elapsed() < FAILOVER,
                "{method} {path} not acknowledged within {FAILOVER:?}: {answer:?}"
            );
            at += 1;
            ids[slot] = format!("w{writer}-{slot}-{n}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let mut record = record.lock().unwrap();
        let documents = record.entry(index.to_owned()).or_default();
        match document {
            Some(document) => documents.insert(id, document),
            None => documents.remove(&id),
        };
    }
    done
}

/// Searches `indices` on each node in turn. A node that is down is passed over; an error or a missing shard may last
/// no longer than a failover.
async fn search(api: Api, indices: String, searcher: usize, stop: Arc<AtomicBool>) -> u64 {
    let body = json!({"size": 5, "sort": [{"n": "desc"}], "aggs": {"teams": {"terms": {"field": "team"}}}});
    let path = format!("/{indices}/_search");
    let mut done = 0;
    let mut failing_since: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed) {
        done += 1;
        let at = searcher + usize::try_from(done).unwrap_or_default();
        if let Ok((status, answer)) = api.send(at, Method::POST, &path, Some(&body)).await {
            if status == StatusCode::OK && answer["_shards"]["failed"] == 0 {
                failing_since = None;
            } else {
                assert!(
                    status == StatusCode::OK || status.is_server_error(),
                    "{path}: {status} {answer}"
                );
                let since = *failing_since.get_or_insert_with(Instant::now);
                assert!(
                    since.elapsed() < FAILOVER,
                    "searches have failed for {:?}: {status} {answer}",
                    since.elapsed()
                );
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    done
}
