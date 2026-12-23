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

/// The fewest requests a writer or searcher sends, however soon the load is told to stop: a slow machine may need
/// longer for them than the test gives it.
const ENOUGH: u64 = 5;

const IDS_PER_WRITER: usize = 60;

/// How long searches may fail in a row, or one write may wait for its acknowledgement: noticing that a node is gone,
/// a failover, and the slowness of a CI runner. A primary waits up to 30 s for a replica that went silent.
const FAILOVER: Duration = Duration::from_mins(1);

/// Every document of an index, by id.
pub type Documents = BTreeMap<String, Value>;

/// What the writers were told, by index.
pub type Record = Arc<Mutex<BTreeMap<String, Documents>>>;

pub struct Load {
    stop: Arc<AtomicBool>,
    tasks: Vec<JoinHandle<()>>,
}

impl Load {
    /// Writers and searchers on `indices`; `round` tells the documents of one load from those of the others.
    pub fn start(api: &Api, indices: &'static [&'static str], record: &Record, round: u64) -> Self {
        Self::start_writing(api, indices, record, round, 1)
    }

    /// As [`Load::start`], the writers sending `_bulk` requests of all their ids.
    pub fn start_bulk(
        api: &Api,
        indices: &'static [&'static str],
        record: &Record,
        round: u64,
    ) -> Self {
        Self::start_writing(api, indices, record, round, IDS_PER_WRITER)
    }

    fn start_writing(
        api: &Api,
        indices: &'static [&'static str],
        record: &Record,
        round: u64,
        batch: usize,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let mut tasks = Vec::new();
        for writer in 0..WRITERS {
            let writer = Writer {
                api: api.clone(),
                index: indices[writer % indices.len()],
                number: writer,
                record: Arc::clone(record),
                stop: Arc::clone(&stop),
            };
            tasks.push(tokio::spawn(writer.write(round, batch)));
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

    /// Lets every request in flight end, and every writer and searcher send [`ENOUGH`]. Fails when one of them did.
    pub async fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for task in self.tasks {
            task.await.expect("a writer or searcher failed");
        }
    }
}

/// One write: the id, and the document it leaves there (`None` deletes it).
type Write = (String, Option<Value>);

struct Writer {
    api: Api,
    index: &'static str,
    number: usize,
    record: Record,
    stop: Arc<AtomicBool>,
}

impl Writer {
    /// Indexes, overwrites and deletes its own ids, `batch` at a time, each until a node acknowledges it. An id whose
    /// write took more than one try is not written again: a try given up on may still be applied later, and changes
    /// nothing then.
    async fn write(self, round: u64, batch: usize) {
        let mut ids: Vec<String> = (0..IDS_PER_WRITER)
            .map(|slot| format!("w{}-{slot}", self.number))
            .collect();
        let mut slots = (0..IDS_PER_WRITER).cycle();
        let mut done = 0;
        while done < ENOUGH || !self.stop.load(Ordering::Relaxed) {
            let slots: Vec<usize> = slots.by_ref().take(batch).collect();
            let mut waiting = BTreeMap::new();
            for &slot in &slots {
                done += 1;
                let team = if done % 2 == 0 { "ops" } else { "dev" };
                let n = round * 1_000_000 + done;
                let document = (done % 7 != 0).then(|| json!({"team": team, "n": n}));
                waiting.insert(slot, (ids[slot].clone(), document));
            }
            let started = Instant::now();
            for at in self.number.. {
                let why = self.attempt(at, &mut waiting).await;
                if waiting.is_empty() {
                    break;
                }
                assert!(
                    started.elapsed() < FAILOVER,
                    "{} writes to {} not acknowledged within {FAILOVER:?}: {why}",
                    waiting.len(),
                    self.index
                );
                for &slot in waiting.keys() {
                    ids[slot] = format!("w{}-{slot}-{round}-{done}", self.number);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }

    /// Sends `waiting` to node `at`, and records and takes out what it acknowledged. Returns why the rest was not.
    async fn attempt(&self, at: usize, waiting: &mut BTreeMap<usize, Write>) -> String {
        let answers = if waiting.len() == 1 {
            let (id, document) = waiting.values().next().expect("one write");
            let method = document.as_ref().map_or(Method::DELETE, |_| Method::PUT);
            let path = format!("/{}/_doc/{id}", self.index);
            self.api
                .send(at, method, &path, document.as_ref())
                .await
                .map(|(status, answer)| vec![(status.as_u16(), answer)])
        } else {
            self.bulk(at, waiting.values()).await
        };
        let answers = match answers {
            Ok(answers) => answers,
            Err(err) => return err,
        };
        let mut why = String::new();
        let slots: Vec<usize> = waiting.keys().copied().collect();
        for (slot, (status, answer)) in slots.into_iter().zip(answers) {
            let absent = status == 404 && answer["result"] == "not_found";
            if (200..300).contains(&status) || absent {
                let (id, document) = waiting.remove(&slot).expect("a waiting write");
                self.acknowledged(id, document);
            } else {
                assert!(status >= 500, "{} refused: {status} {answer}", self.index);
                why = format!("{status} {answer}");
            }
        }
        why
    }

    /// The status and the answer of each of `writes`, or why there is none.
    async fn bulk(
        &self,
        at: usize,
        writes: impl Iterator<Item = &Write>,
    ) -> Result<Vec<(u16, Value)>, String> {
        let mut lines = Vec::new();
        for (id, document) in writes {
            let kind = document.as_ref().map_or("delete", |_| "index");
            lines.push(json!({kind: {"_id": id}}).to_string());
            lines.extend(document.as_ref().map(Value::to_string));
        }
        let path = format!("/{}/_bulk", self.index);
        let (status, answer) = self
            .api
            .send_lines(at, &path, lines.join("\n") + "\n")
            .await?;
        let items = answer["items"]
            .as_array()
            .ok_or_else(|| format!("{status} {answer}"))?;
        let result = |item: &Value| {
            let result = item.as_object()?.values().next()?.clone();
            let status = u16::try_from(result["status"].as_u64()?).ok()?;
            Some((status, result))
        };
        Ok(items.iter().filter_map(result).collect())
    }

    fn acknowledged(&self, id: String, document: Option<Value>) {
        let mut record = self.record.lock().unwrap();
        let documents = record.entry(self.index.to_owned()).or_default();
        match document {
            Some(document) => documents.insert(id, document),
            None => documents.remove(&id),
        };
    }
}

/// Searches `indices` on each node in turn. A node that is down is passed over; an error or a missing shard may last
/// no longer than a failover.
async fn search(api: Api, indices: String, searcher: usize, stop: Arc<AtomicBool>) {
    let body = json!({"size": 5, "sort": [{"n": "desc"}], "aggs": {"teams": {"terms": {"field": "team"}}}});
    let path = format!("/{indices}/_search");
    let mut done = 0;
    let mut failing_since: Option<Instant> = None;
    while done < ENOUGH || !stop.load(Ordering::Relaxed) {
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
}
